use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_spawn::Group;

/// Stdout of `git -C dir args` on exit 0; `None` when it cannot run, fails or exceeds `timeout`. `index` becomes
/// `GIT_INDEX_FILE`.
pub(crate) fn run(
    dir: &Path,
    args: &[&str],
    index: Option<&Path>,
    timeout: Duration,
) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args);

    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    let done = ob_spawn::run(&mut cmd, &[], timeout, Group::Shared).ok()?;

    (!done.timed_out && done.status.success())
        .then(|| String::from_utf8_lossy(&done.stdout).into_owned())
}

pub(crate) fn run_trim(
    dir: &Path,
    args: &[&str],
    index: Option<&Path>,
    timeout: Duration,
) -> Option<String> {
    run(dir, args, index, timeout).map(|text| crate::js::js_trim(&text).to_owned())
}
