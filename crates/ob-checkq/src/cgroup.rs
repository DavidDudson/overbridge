use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const PROBE_LIMIT: Duration = Duration::from_secs(5);

const WRAPPER: &str = r#"trap : TERM INT HUP
cg=
while IFS= read -r line; do
  case $line in 0::*) cg=${line#0::} ;; esac
done </proc/self/cgroup
dir=/sys/fs/cgroup$cg
case $dir in *.scope) printf '%s\n' "$dir" >"$0.scope" ;; esac
"$@"
code=$?
if [ -r "$dir/memory.peak" ] && [ -r "$dir/cpu.stat" ]; then
  read -r peak <"$dir/memory.peak"
  while read -r key value; do
    [ "$key" = usage_usec ] && usec=$value
  done <"$dir/cpu.stat"
  printf '%s %s\n' "$peak" "$usec" >"$0"
fi
exit "$code""#;

/// macOS has no cgroups. Its `time` counts the CPU of every waited-for descendant, but its peak is the largest
/// single process, not their sum.
const BSD_TIME: &str = "/usr/bin/time";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub peak_bytes: u64,
    pub cpu_ms: u64,
    /// Time of one whole GPU the run's processes used; none where it cannot be read.
    pub gpu_ms: Option<u64>,
}

fn parse(text: &str) -> Option<Usage> {
    let (peak, usec) = text.trim().split_once(' ')?;

    Some(Usage {
        peak_bytes: peak.parse().ok()?,
        cpu_ms: usec.parse::<u64>().ok()?.checked_div(1_000)?,
        gpu_ms: None,
    })
}

/// Seconds as `time` prints them, `12.34` or `12,34` by locale, in milliseconds.
fn millis(text: &str) -> Option<u64> {
    let (whole, hundredths) = text.split_once(['.', ','])?;
    let hundredths = (hundredths.len() == 2).then_some(hundredths)?;

    whole
        .parse::<u64>()
        .ok()?
        .checked_mul(1_000)?
        .checked_add(hundredths.parse::<u64>().ok()?.checked_mul(10)?)
}

/// A macOS `time -l` report: `real user sys` on one line, then one count per line, the peak in bytes.
fn parse_time(text: &str) -> Option<Usage> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let before = |label: &str| {
        words
            .windows(2)
            .find_map(|pair| (pair.get(1) == Some(&label)).then(|| pair.first().copied())?)
    };
    let peak = text
        .lines()
        .find_map(|line| line.trim().strip_suffix("maximum resident set size"))?;

    Some(Usage {
        peak_bytes: peak.trim().parse().ok()?,
        cpu_ms: millis(before("user")?)?.checked_add(millis(before("sys")?)?)?,
        gpu_ms: None,
    })
}

fn timed(cmd: &[String], report: &Path) -> Vec<String> {
    [BSD_TIME, "-l", "-o"]
        .into_iter()
        .map(str::to_owned)
        .chain([report.to_string_lossy().into_owned()])
        .chain(cmd.iter().cloned())
        .collect()
}

fn wrap(cmd: &[String], report: &Path) -> Vec<String> {
    let scope = [
        "systemd-run",
        "--user",
        "--scope",
        "--quiet",
        "--collect",
        "--expand-environment=no",
        "--property=MemoryAccounting=yes",
        "--property=OOMPolicy=continue",
        "--",
        "bash",
        "-p",
        "-c",
        WRAPPER,
    ];

    scope
        .into_iter()
        .map(str::to_owned)
        .chain([report.to_string_lossy().into_owned()])
        .chain(cmd.iter().cloned())
        .collect()
}

/// The cgroup of a scoped run, read back from beside its usage report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope(PathBuf);

impl Scope {
    /// `SIGKILL` everything left in the scope, such as a child that left the process group.
    /// A scope that is already gone is not an error.
    pub fn kill(&self) {
        drop(fs::write(self.0.join("cgroup.kill"), "1"));
    }
}

fn scope_file(report: &Path) -> PathBuf {
    let mut name = report.as_os_str().to_owned();
    name.push(".scope");

    PathBuf::from(name)
}

pub(crate) fn take_scope(report: &Path) -> Option<Scope> {
    let name = scope_file(report);
    let text = fs::read_to_string(&name).ok()?;
    drop(fs::remove_file(&name));

    Some(Scope(PathBuf::from(text.trim_end())))
}

/// The processes of a run that is still going, whichever process group each is in.
pub(crate) fn members(report: &Path) -> BTreeSet<u32> {
    fs::read_to_string(scope_file(report))
        .and_then(|dir| fs::read_to_string(Path::new(dir.trim_end()).join("cgroup.procs")))
        .map_or_else(
            |_| BTreeSet::new(),
            |text| text.lines().filter_map(|pid| pid.parse().ok()).collect(),
        )
}

pub(crate) fn take(report: &Path) -> Option<Usage> {
    let text = fs::read_to_string(report).ok()?;
    drop(fs::remove_file(report));

    parse(&text).or_else(|| parse_time(&text))
}

pub(crate) fn resolved(
    cmd: &[String],
    cwd: Option<&Path>,
    env: &[(String, String)],
) -> Option<Vec<String>> {
    let (program, args) = cmd.split_first()?;
    let base = cwd.map_or_else(
        || std::env::current_dir().ok(),
        |dir| Some(dir.to_path_buf()),
    )?;
    let found = if program.contains('/') {
        Some(base.join(program)).filter(|path| ob_spawn::is_executable(path))
    } else {
        let paths = env
            .iter()
            .rev()
            .find(|(key, _)| key == "PATH")
            .map(|(_, value)| OsString::from(value))
            .or_else(|| std::env::var_os("PATH"))?;
        std::env::split_paths(&paths)
            .map(|dir| base.join(dir).join(program))
            .find(|path| ob_spawn::is_executable(path))
    }?;

    Some(
        std::iter::once(found.to_str()?.to_owned())
            .chain(args.iter().cloned())
            .collect(),
    )
}

/// Rewrites a command so it reports its usage to a path.
type Measure = fn(&[String], &Path) -> Vec<String>;

/// How this system measures a run, if it can.
fn measurer() -> Option<Measure> {
    if cfg!(target_os = "linux") {
        Some(wrap)
    } else if cfg!(target_os = "macos") {
        Some(timed)
    } else {
        None
    }
}

fn probe(cmd: &[String], report: &Path) -> bool {
    let Some((program, args)) = cmd.split_first() else {
        return false;
    };
    let ran = ob_spawn::capture(Command::new(program).args(args), PROBE_LIMIT);

    drop(take_scope(report));

    ran.is_ok() && take(report).is_some()
}

#[must_use]
pub fn scoped(cmd: &[String], report: &Path) -> Option<Vec<String>> {
    let measure = measurer().filter(|_| !cmd.is_empty())?;

    probe(&measure(&["true".to_owned()], report), report).then(|| measure(cmd, report))
}

#[cfg(test)]
mod tests {
    use super::{BTreeSet, Usage, members, parse, parse_time};

    #[test]
    fn lists_the_processes_of_a_running_scope() {
        let dir = tempfile::tempdir().expect("tempdir");
        let report = dir.path().join("usage");
        std::fs::write(dir.path().join("cgroup.procs"), "7\n9\n").expect("procs");
        std::fs::write(
            dir.path().join("usage.scope"),
            format!("{}\n", dir.path().display()),
        )
        .expect("scope");

        assert_eq!(members(&report), BTreeSet::from([7, 9]));
    }

    #[test]
    fn reads_a_macos_time_report_in_either_locale() {
        let peak = "             1234944  maximum resident set size\n";
        let used = |cpu_ms| {
            Some(Usage {
                peak_bytes: 1_234_944,
                cpu_ms,
                gpu_ms: None,
            })
        };
        let cases = [
            (
                format!("        3.10 real         2.05 user         0.40 sys\n{peak}"),
                used(2_450),
            ),
            (
                format!("        3,10 real        12,00 user         0,01 sys\n{peak}"),
                used(12_010),
            ),
            (
                "        3.10 real         2.05 user         0.40 sys\n".to_owned(),
                None,
            ),
            (peak.to_owned(), None),
        ];

        for (text, expected) in cases {
            assert_eq!(parse_time(&text), expected, "{text:?}");
        }
    }

    #[test]
    fn reads_a_report_and_refuses_a_partial_one() {
        let cases = [
            (
                "1048576 2500999\n",
                Some(Usage {
                    peak_bytes: 1_048_576,
                    cpu_ms: 2_500,
                    gpu_ms: None,
                }),
            ),
            ("1048576 \n", None),
            ("max 10\n", None),
            ("", None),
        ];

        for (text, expected) in cases {
            assert_eq!(parse(text), expected, "{text:?}");
        }
    }
}
