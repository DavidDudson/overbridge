use std::path::Path;
use std::process::Command;
use std::time::Duration;
use std::fs;

const PROBE_LIMIT: Duration = Duration::from_secs(5);

const WRAPPER: &str = r#"trap : TERM INT HUP
out=$1
shift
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
  printf '%s %s\n' "$peak" "$usec" >"$out"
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
        "--",
        "/bin/sh",
        "-c",
        WRAPPER,
        "sh",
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

fn probe(report: &Path) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    let cmd = wrap(&["true".to_owned()], report);
    let Some((program, args)) = cmd.split_first() else {
        return false;
    };
    let ran = ob_spawn::capture(Command::new(program).args(args), PROBE_LIMIT);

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
