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

/// Whether a `pull` short-flag cluster holds `-r`: it stops at a flag that takes a value (`-Xours` is a merge option, not `-r`).
fn short_rebase(arg: &str) -> bool {
    let Some(flags) = arg
        .strip_prefix('-')
        .filter(|flags| !flags.starts_with('-'))
    else {
        return false;
    };

    flags
        .chars()
        .take_while(|flag| !matches!(flag, 'X' | 's' | 'S' | 'j' | 'e'))
        .any(|flag| flag == 'r')
}

/// Global options that take their value as the next word.
const VALUED: [&str; 4] = [
    "--namespace",
    "--super-prefix",
    "--config-env",
    "--attr-source",
];

fn truthy(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "true" | "merges" | "interactive" | "1" | "yes" | "on"
    )
}

/// Whether `git <sub> <rest>` rebases: `rebase`, or a `pull` that a flag (the last one wins) or `pull.rebase` turns into one.
pub(crate) fn rebasing(sub: &str, rest: &[String], configured: Option<bool>) -> bool {
    match sub {
        "rebase" => !rest
            .iter()
            .any(|arg| matches!(arg.as_str(), "--abort" | "--quit")),
        "pull" => rest
            .iter()
            .filter_map(|arg| match arg.as_str() {
                "--rebase" => Some(true),
                "--no-rebase" => Some(false),
                other => other.strip_prefix("--rebase=").map_or_else(
                    || short_rebase(other).then_some(true),
                    |mode| Some(!matches!(mode, "false" | "no" | "0" | "off")),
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
                let (key, value) =
                    next.as_deref()
                        .map_or(("", None), |pair| match pair.split_once('=') {
                            Some((key, value)) => (key, Some(value)),
                            None => (pair, None),
                        });

                if key.eq_ignore_ascii_case("pull.rebase") {
                    configured = Some(value.is_none_or(truthy));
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
            other if VALUED.contains(&other) => at = at.saturating_add(2),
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

/// The folders the command may run in when it rebases: `cwd`, and where each `cd` before the last piece that rebases or pulls may
/// have moved (a `cd` that may have failed keeps both). A `cd` after it cannot change where the rebase ran.
fn start_dirs(cmd: &str, expand: &dyn Fn(&Path, &str) -> PathBuf, cwd: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![cwd.to_path_buf()];
    let view = shell_view(cmd)
        .replace("&&", "\n")
        .replace("||", "\n")
        .replace(';', "\n");

    let pieces: Vec<&str> = view.lines().collect();
    let last = pieces
        .iter()
        .rposition(|piece| piece.contains("rebase") || piece.contains("pull"))
        .unwrap_or(pieces.len());

    for piece in pieces.iter().take(last) {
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

    let dynamic = |part: &String| part.contains('$') || part.contains('`');

    if targets.iter().any(|target| {
        target.chain.iter().any(dynamic)
            || target.git_dir.iter().any(dynamic)
            || target.work_tree.iter().any(dynamic)
    }) {
        return Some(SHARED_REBASE.to_owned());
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
    #[case::rebase_abort("git rebase --abort", false)]
    #[case::rebase_quit("git -C /w/.bare/a.git rebase --quit", false)]
    #[case::pull_merge_option("git pull -Xours origin main", false)]
    #[case::pull_value_flag_first("git pull -sXr", false)]
    #[case::pull_rebase_no("git pull --rebase=no", false)]
    #[case::pull_config_bare_key("git -c pull.rebase pull", true)]
    #[case::valued_global_option("git --namespace n -C /w/.bare/a.git rebase main", true)]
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

    fn reason(cmd: &str) -> bool {
        let expand = |dir: &Path, part: &str| dir.join(part);
        let shared = |abs: &Path| abs.starts_with("/w/.bare") || abs.starts_with("/w/@explore");

        rebase_reason(cmd, Path::new("/w/ws1/app"), &expand, &shared).is_some()
    }

    #[rstest]
    #[case::worktree("git rebase main", false)]
    #[case::bare_by_flag("git -C /w/.bare/a.git rebase main", true)]
    #[case::bare_by_cd("cd /w/.bare/a.git && git pull --rebase", true)]
    #[case::cd_after_the_rebase("git rebase main && cd /w/.bare/a.git && git fetch", false)]
    #[case::cd_before_a_second_rebase("cd /w/.bare/a.git; git fetch; git rebase main", true)]
    #[case::variable_target("git -C \"$BARE\" rebase main", true)]
    #[case::merge_in_bare("git -C /w/.bare/a.git merge --ff-only origin/main", false)]
    #[case::abort_in_bare("git -C /w/.bare/a.git rebase --abort", false)]
    #[case::git_dir_bare("git --git-dir=/w/.bare/a.git pull -r", true)]
    #[case::message_text("git commit -m 'x && git rebase' && cd /w/.bare/a.git", false)]
    fn which_commands_are_refused(#[case] cmd: &str, #[case] refused: bool) {
        assert_eq!(reason(cmd), refused, "{cmd}");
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
