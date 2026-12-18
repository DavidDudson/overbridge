//! `git rebase` and `git pull --rebase` aimed at a shared checkout.
//!
//! A shared checkout is a folder under the root that is not this workspace's: the bare clones in `.bare/`, the `@explore/`
//! checkouts, another workspace's folder. Every worktree hangs off a bare clone, so a rebase run there rewrites refs and the
//! index while fetches and other workspaces' git take the same locks (`index.lock`, `packed-refs.lock`). The target is the call's
//! folder, a `cd` before it, `-C`, `--git-dir`, `--work-tree` or `GIT_DIR`/`GIT_WORK_TREE`.

use std::path::{Path, PathBuf};

use ob_shellview::{Invocation, cd_target, command_invocations, shell_view};

/// What the denial tells the agent to do instead.
pub(crate) const SHARED_REBASE: &str = "`git rebase` and `git pull --rebase` are not allowed in a shared checkout (a bare clone, an @explore checkout or another workspace's folder): every worktree shares its locks, so a rebase there collides with fetches and other workspaces' git (index.lock, packed-refs.lock). Fetch, then `git merge --ff-only origin/<branch>`, or do the rebase inside a workspace worktree";

/// Where one `git` call that rebases points, as written.
#[derive(Debug, Default, PartialEq, Eq)]
struct Target {
    /// The `-C` folders, applied in order.
    chain: Vec<String>,
    git_dir: Option<String>,
    work_tree: Option<String>,
}

fn truthy(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "true" | "merges" | "interactive" | "1" | "yes" | "on"
    )
}

/// Whether `git <sub> <rest>` rebases: `rebase`, or a `pull` that a flag (the last one wins) or `pull.rebase` turns into one.
pub(crate) fn rebasing(sub: &str, rest: &[String], configured: Option<bool>) -> bool {
    match sub {
        "rebase" => true,
        "pull" => rest
            .iter()
            .filter_map(|arg| match arg.as_str() {
                "--rebase" => Some(true),
                "--no-rebase" => Some(false),
                other => other.strip_prefix("--rebase=").map_or_else(
                    || {
                        (other.starts_with('-') && !other.starts_with("--") && other.contains('r'))
                            .then_some(true)
                    },
                    |mode| Some(mode != "false"),
                ),
            })
            .next_back()
            .or(configured)
            .unwrap_or(false),
        _ => false,
    }
}

fn rebase_target(call: &Invocation) -> Option<Target> {
    if call.program != "git" {
        return None;
    }

    let mut target = Target::default();
    let mut configured = None;
    let mut at = 0;

    while let Some(arg) = call.args.get(at).filter(|arg| arg.starts_with('-')) {
        let next = call.args.get(at.saturating_add(1)).cloned();

        match arg.as_str() {
            "-C" => {
                target.chain.extend(next);
                at = at.saturating_add(2);
            }
            "-c" => {
                if let Some(value) = next
                    .as_deref()
                    .and_then(|pair| pair.split_once('='))
                    .filter(|(key, _)| key.eq_ignore_ascii_case("pull.rebase"))
                    .map(|(_, value)| truthy(value))
                {
                    configured = Some(value);
                }
                at = at.saturating_add(2);
            }
            "--git-dir" => {
                target.git_dir = next;
                at = at.saturating_add(2);
            }
            "--work-tree" => {
                target.work_tree = next;
                at = at.saturating_add(2);
            }
            other => {
                if let Some(value) = other.strip_prefix("--git-dir=") {
                    target.git_dir = Some(value.to_owned());
                } else if let Some(value) = other.strip_prefix("--work-tree=") {
                    target.work_tree = Some(value.to_owned());
                }
                at = at.saturating_add(1);
            }
        }
    }

    let sub = call.args.get(at)?;
    let rest = call.args.get(at.saturating_add(1)..).unwrap_or_default();

    if !rebasing(sub, rest, configured) {
        return None;
    }

    let env = |name: &str| {
        call.env
            .iter()
            .find_map(|word| word.strip_prefix(name)?.strip_prefix('='))
            .map(str::to_owned)
    };

    target.git_dir = target.git_dir.or_else(|| env("GIT_DIR"));
    target.work_tree = target.work_tree.or_else(|| env("GIT_WORK_TREE"));

    Some(target)
}

/// The folders the command may run in: `cwd`, and where each `cd` in it may have moved (a `cd` that may have failed keeps both).
fn start_dirs(cmd: &str, expand: &dyn Fn(&Path, &str) -> PathBuf, cwd: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![cwd.to_path_buf()];
    let view = shell_view(cmd)
        .replace("&&", "\n")
        .replace("||", "\n")
        .replace(';', "\n");

    for piece in view.lines() {
        let Some(dest) = cd_target(piece) else {
            continue;
        };
        let moved: Vec<PathBuf> = dirs.iter().map(|dir| expand(dir, &dest)).collect();

        for dir in moved {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }

    dirs
}

/// The denial for a `git` call in `cmd` that rebases a shared checkout, else `None`. `expand` resolves a path named in a folder and
/// `shared` says whether a resolved path is a shared checkout.
pub(crate) fn rebase_reason(
    cmd: &str,
    cwd: &Path,
    expand: &dyn Fn(&Path, &str) -> PathBuf,
    shared: &dyn Fn(&Path) -> bool,
) -> Option<String> {
    let targets: Vec<Target> = command_invocations(cmd)
        .iter()
        .filter_map(rebase_target)
        .collect();

    if targets.is_empty() {
        return None;
    }

    let dirs = start_dirs(cmd, expand, cwd);

    targets
        .iter()
        .flat_map(|target| {
            dirs.iter().flat_map(move |dir| {
                let base = target
                    .chain
                    .iter()
                    .fold(dir.clone(), |at, part| expand(&at, part));
                let named: Vec<PathBuf> = [&target.git_dir, &target.work_tree]
                    .into_iter()
                    .flatten()
                    .map(|part| expand(&base, part))
                    .collect();

                if named.is_empty() { vec![base] } else { named }
            })
        })
        .any(|abs| shared(&abs))
        .then(|| SHARED_REBASE.to_owned())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn target_of(cmd: &str) -> Option<Target> {
        command_invocations(cmd).iter().find_map(rebase_target)
    }

    fn chained(parts: &[&str]) -> Target {
        Target {
            chain: parts.iter().map(|part| (*part).to_owned()).collect(),
            ..Target::default()
        }
    }

    #[rstest]
    #[case::rebase("git rebase origin/main", true)]
    #[case::rebase_continue("git rebase --continue", true)]
    #[case::pull_rebase("git pull --rebase", true)]
    #[case::pull_rebase_mode("git pull --rebase=merges origin main", true)]
    #[case::pull_rebase_false("git pull --rebase=false", false)]
    #[case::pull_short("git pull -r", true)]
    #[case::pull_cluster("git pull -qr", true)]
    #[case::pull_config("git -c pull.rebase=true pull", true)]
    #[case::pull_config_overridden("git -c pull.rebase=true pull --no-rebase", false)]
    #[case::pull_config_false("git -c pull.rebase=false pull", false)]
    #[case::pull_ff_only("git pull --ff-only", false)]
    #[case::pull_plain("git pull", false)]
    #[case::merge("git merge --ff-only origin/main", false)]
    #[case::fetch("git fetch origin --prune", false)]
    #[case::other_program("echo git rebase", false)]
    #[case::commit_message("git commit -m 'git rebase'", false)]
    fn which_calls_rebase(#[case] cmd: &str, #[case] rebases: bool) {
        assert_eq!(target_of(cmd).is_some(), rebases, "{cmd}");
    }

    #[rstest]
    #[case::plain("git rebase main", Some(Target::default()))]
    #[case::dir("git -C /w/.bare/app.git rebase main", Some(chained(&["/w/.bare/app.git"])))]
    #[case::dirs("git -C a -C b pull --rebase", Some(chained(&["a", "b"])))]
    #[case::git_dir(
        "git --git-dir=/w/.bare/app.git rebase main",
        Some(Target { git_dir: Some("/w/.bare/app.git".to_owned()), ..Target::default() })
    )]
    #[case::git_dir_split(
        "git --git-dir /g --work-tree /t rebase main",
        Some(Target { git_dir: Some("/g".to_owned()), work_tree: Some("/t".to_owned()), ..Target::default() })
    )]
    #[case::env(
        "GIT_DIR=/g git rebase main",
        Some(Target { git_dir: Some("/g".to_owned()), ..Target::default() })
    )]
    fn where_a_rebase_points(#[case] cmd: &str, #[case] want: Option<Target>) {
        assert_eq!(target_of(cmd), want, "{cmd}");
    }
}
