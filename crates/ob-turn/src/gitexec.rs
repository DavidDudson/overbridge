use std::path::Path;
use std::time::Duration;

use ob_gitrun::Git;

/// Stdout of `git -C dir args` on exit 0; `None` when it cannot run, fails or exceeds `timeout`. `index` becomes
/// `GIT_INDEX_FILE`.
pub(crate) fn run(
    dir: &Path,
    args: &[&str],
    index: Option<&Path>,
    timeout: Duration,
) -> Option<String> {
    let done = Git::at(dir)
        .args(args)
        .envs(index.map(|path| ("GIT_INDEX_FILE", path)))
        .run(timeout)
        .ok()?;

    done.ok.then_some(done.stdout)
}

pub(crate) fn run_trim(
    dir: &Path,
    args: &[&str],
    index: Option<&Path>,
    timeout: Duration,
) -> Option<String> {
    run(dir, args, index, timeout).map(|text| crate::js::js_trim(&text).to_owned())
}
