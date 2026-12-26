use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub peak_bytes: u64,
    pub cpu_ms: u64,
}

fn parse(text: &str) -> Option<Usage> {
    let (peak, usec) = text.trim().split_once(' ')?;

    Some(Usage {
        peak_bytes: peak.parse().ok()?,
        cpu_ms: usec.parse::<u64>().ok()?.checked_div(1_000)?,
    })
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

pub(crate) fn take_scope(report: &Path) -> Option<Scope> {
    let mut name = report.as_os_str().to_owned();
    name.push(".scope");
    let text = fs::read_to_string(&name).ok()?;
    drop(fs::remove_file(&name));

    Some(Scope(PathBuf::from(text.trim_end())))
}

pub(crate) fn take(report: &Path) -> Option<Usage> {
    let text = fs::read_to_string(report).ok()?;
    drop(fs::remove_file(report));

    parse(&text)
}

fn is_program(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0)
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
        Some(base.join(program)).filter(|path| is_program(path))
    } else {
        let paths = env
            .iter()
            .rev()
            .find(|(key, _)| key == "PATH")
            .map(|(_, value)| OsString::from(value))
            .or_else(|| std::env::var_os("PATH"))?;
        std::env::split_paths(&paths)
            .map(|dir| base.join(dir).join(program))
            .find(|path| is_program(path))
    }?;

    Some(
        std::iter::once(found.to_str()?.to_owned())
            .chain(args.iter().cloned())
            .collect(),
    )
}

fn probe(report: &Path) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    let cmd = wrap(&["true".to_owned()], report);
    let Some((program, args)) = cmd.split_first() else {
        return false;
    };
    let ran = ob_spawn::capture(Command::new(program).args(args), PROBE_LIMIT);

    drop(take_scope(report));

    ran.is_ok() && take(report).is_some()
}

#[must_use]
pub fn scoped(cmd: &[String], report: &Path) -> Option<Vec<String>> {
    (!cmd.is_empty() && probe(report)).then(|| wrap(cmd, report))
}

#[cfg(test)]
mod tests {
    use super::{Usage, parse};

    #[test]
    fn reads_a_report_and_refuses_a_partial_one() {
        let cases = [
            (
                "1048576 2500999\n",
                Some(Usage {
                    peak_bytes: 1_048_576,
                    cpu_ms: 2_500,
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
