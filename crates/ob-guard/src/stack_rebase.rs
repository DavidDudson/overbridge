//! A stopped `gh stack rebase` of another workspace. gh-stack keeps one rebase journal per clone, so `--abort` or
//! `--continue` from any worktree acts on it, and its refusal of a new rebase says to run one of the two.

use std::path::{Path, PathBuf};

use ob_shellview::{Vocabulary, command_invocations};
use serde_json::Value;

use crate::gh_write::without_repo;
use crate::shared_git::start_dirs;

const JOURNAL: &str = "gh-stack-rebase-state";

fn rebases(command: &str, vocabulary: Vocabulary) -> bool {
    command_invocations(command, vocabulary).iter().any(|call| {
        let mut words = without_repo(&call.args).filter(|word| !word.starts_with('-'));
        let sub = match call.program.as_str() {
            "gh" if words.next() == Some("stack") => words.next(),
            "gs" => words.next(),
            _ => None,
        };

        matches!(sub, Some("rebase" | "sync"))
            && !call.args.iter().any(|arg| arg == "--help" || arg == "-h")
    })
}

/// The git directory all worktrees of the checkout holding `dir` share.
fn common_dir(dir: &Path) -> Option<PathBuf> {
    let dot_git = dir
        .ancestors()
        .map(|folder| folder.join(".git"))
        .find(|path| path.exists())?;

    if dot_git.is_dir() {
        return Some(dot_git);
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let admin = dot_git.parent()?.join(text.strip_prefix("gitdir:")?.trim());

    match std::fs::read_to_string(admin.join("commondir")) {
        Ok(common) => Some(admin.join(common.trim())),
        Err(_) => Some(admin),
    }
}

/// The worktree the journal's rebase started in, `None` when it does not say; `Err` when there is no journal.
fn started_in(common: &Path) -> Result<Option<PathBuf>, ()> {
    let text = match std::fs::read_to_string(common.join(JOURNAL)) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Err(()),
        Err(_) => return Ok(None),
    };

    Ok(serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|journal| {
            journal
                .pointer("/worktrees/origin/path")
                .and_then(Value::as_str)
                .map(PathBuf::from)
        }))
}

fn reason(origin: Option<&Path>) -> String {
    let (whose, next) = origin.filter(|path| path.exists()).map_or_else(
        || {
            (
                "a worktree that is gone or unnamed".to_owned(),
                "Waiting will not clear it: ask the user to abort it, through `overbridge request`",
            )
        },
        |path| {
            (
                path.display().to_string(),
                "Do other work or `git push`, or wait (`overbridge wait <this workspace> --until after:30m`), then rerun",
            )
        },
    );

    format!(
        "a `gh stack rebase` started in {whose} is stopped, and gh-stack keeps one rebase state for the whole clone. `--abort` or `--continue` here would act on that rebase: leave it alone, whatever gh-stack's message says. {next}"
    )
}

/// `expand` resolves a path named in a folder; `mine` says whether a worktree belongs to this workspace.
pub(crate) fn refusal(
    command: &str,
    cwd: &Path,
    expand: &dyn Fn(&Path, &str) -> PathBuf,
    mine: &dyn Fn(&Path) -> bool,
    vocabulary: Vocabulary,
) -> Option<String> {
    if !command.contains("rebase") && !command.contains("sync") || !rebases(command, vocabulary) {
        return None;
    }

    start_dirs(command, expand, cwd, &["rebase", "sync"])
        .iter()
        .filter_map(|dir| common_dir(dir))
        .filter_map(|common| started_in(&common).ok())
        .find(|origin| !origin.as_deref().is_some_and(mine))
        .map(|origin| reason(origin.as_deref()))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

    /// Worktree `ws1/app` of a bare clone whose journal holds `journal`.
    fn clone_with(journal: Option<&str>) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let admin = root.path().join("app.git/worktrees/app");
        let tree = root.path().join("ws1/app");
        std::fs::create_dir_all(&admin).unwrap();
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(admin.join("commondir"), "../..\n").unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
        if let Some(journal) = journal {
            std::fs::write(root.path().join("app.git").join(JOURNAL), journal).unwrap();
        }

        root
    }

    const THEIRS: &str = r#"{"worktrees":{"origin":{"path":"/w/ws2/app"}}}"#;
    const OURS: &str = r#"{"worktrees":{"origin":{"path":"/w/ws1/app"}}}"#;

    #[rstest]
    #[case::abort(Some(THEIRS), "gh stack rebase --abort", true)]
    #[case::resume(Some(THEIRS), "gh stack rebase --continue", true)]
    #[case::fresh(Some(THEIRS), "gh stack rebase", true)]
    #[case::sync(Some(THEIRS), "gh stack sync", true)]
    #[case::alias(Some(THEIRS), "gs rebase --abort", true)]
    #[case::read(Some(THEIRS), "gh stack view", false)]
    #[case::plain_git(Some(THEIRS), "git rebase --abort", false)]
    #[case::own(Some(OURS), "gh stack rebase --abort", false)]
    #[case::no_journal(None, "gh stack rebase", false)]
    #[case::no_origin(Some("{}"), "gh stack rebase --abort", true)]
    #[case::broken(Some("{"), "gh stack rebase --continue", true)]
    fn only_another_workspaces_rebase_is_protected(
        #[case] journal: Option<&str>,
        #[case] command: &str,
        #[case] refused: bool,
    ) {
        let root = clone_with(journal);
        let expand = |dir: &Path, part: &str| dir.join(part);
        let mine = |path: &Path| path.starts_with("/w/ws1");

        let got = refusal(command, &root.path().join("ws1/app"), &expand, &mine, WORDS);

        assert_eq!(got.is_some(), refused, "{command}");
    }

    #[test]
    fn a_journal_of_a_gone_worktree_is_not_worth_waiting_for() {
        let root = clone_with(Some(THEIRS));
        let expand = |dir: &Path, part: &str| dir.join(part);

        let got = refusal(
            "gh stack rebase",
            &root.path().join("ws1/app"),
            &expand,
            &|_| false,
            WORDS,
        )
        .unwrap();

        assert_eq!(got.contains("Waiting will not clear it"), true, "{got}");
    }

    #[rstest]
    #[case::rebase("cd ws1/app && gh stack rebase --abort")]
    #[case::sync_after_a_pull("git pull --ff-only && cd ws1/app && gh stack sync")]
    fn a_cd_into_the_worktree_is_followed(#[case] command: &str) {
        let root = clone_with(Some(THEIRS));
        let expand = |dir: &Path, part: &str| dir.join(part);

        let got = refusal(command, root.path(), &expand, &|_| false, WORDS);

        assert_eq!(got.is_some(), true, "{command}");
    }
}
