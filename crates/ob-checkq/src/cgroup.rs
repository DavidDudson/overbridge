use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const PROBE_LIMIT: Duration = Duration::from_secs(5);
const CANARY: &str = "overbridge//probe";

const WRAPPER: &str = r#"trap : TERM INT HUP
"$@"
code=$?
cg=
while IFS= read -r line; do
  case $line in 0::*) cg=${line#0::} ;; esac
done </proc/self/cgroup
dir=/sys/fs/cgroup$cg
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

struct Probe {
    keeps_odd_names: bool,
}

fn probe(report: &Path) -> Option<Probe> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let cmd = wrap(&["printenv".to_owned(), CANARY.to_owned()], report);
    let (program, args) = cmd.split_first()?;
    let ran = ob_spawn::capture(
        Command::new(program).args(args).env(CANARY, "kept"),
        PROBE_LIMIT,
    )
    .ok()?;
    take(report)?;

    Some(Probe {
        keeps_odd_names: ran.stdout.trim() == "kept",
    })
}

fn is_plain(name: &str) -> bool {
    !name.starts_with(|ch: char| ch.is_ascii_digit())
        && !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

#[must_use]
pub fn scoped(cmd: &[String], env: &[(String, String)], report: &Path) -> Option<Vec<String>> {
    if cmd.is_empty() {
        return None;
    }
    let found = probe(report)?;
    let inherited = std::env::vars_os().map(|(name, _)| name);
    let added = env.iter().map(|(name, _)| name.into());
    let unchanged = found.keeps_odd_names
        || inherited
            .chain(added)
            .all(|name| name.to_str().is_some_and(is_plain));

    unchanged.then(|| wrap(cmd, report))
}

#[cfg(test)]
mod tests {
    use super::{Usage, is_plain, parse};

    #[test]
    fn only_shell_identifiers_are_plain_names() {
        let cases = [
            ("PATH", true),
            ("_x9", true),
            ("out", true),
            ("", false),
            ("9x", false),
            ("a//b", false),
            ("BASH_FUNC_f%%", false),
        ];

        for (name, expected) in cases {
            assert_eq!(is_plain(name), expected, "{name:?}");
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
