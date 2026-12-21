//! The text rules of `BASH_RULES` and the review environment's `GH_WRITES` in `src/guard.ts`: a pattern over the command as `shellView` shows it.

use std::sync::LazyLock;

use ob_shellview::js::re;
use regress::Regex;

use crate::tools::PROPOSE_CALL;

/// `git`, optionally followed by global options like `-C dir` or `--no-pager`.
macro_rules! git {
    () => {
        r"\bgit(?:\s+(?:-[cC]\s+\S+|--?[\w.-]+(?:=\S+)?))*\s+"
    };
}

/// Command position: start of line, or after a separator, subshell or backtick; optional path prefix.
macro_rules! cmd {
    () => {
        r"(?:^|[;&|(\x60\n])\s*(?:\S*/)?"
    };
}

macro_rules! gh_stack {
    () => {
        concat!(cmd!(), r"(?:gh\s+stack|gs)\s+")
    };
}

/// No ` -- ` (pathspec) later in the same command.
macro_rules! end {
    () => {
        r"(?![^;&|\n]*\s--(?:\s|$))"
    };
}

macro_rules! gh_reads {
    () => {
        r"(?:pr\s+(?:view|diff|checks|list|status)|issue\s+(?:view|list|status)|repo\s+view|search\b|auth\s+status|--version|--help|api\b)"
    };
}

pub(crate) const REVIEW_BLOCK: &str = "this is a review environment: nothing is posted, pushed or changed on GitHub. Hold the feedback with `overbridge review hold`; the user posts it";

/// The rules every workspace shell command passes, in order.
pub(crate) static BASH_RULES: LazyLock<Vec<(Regex, String)>> = LazyLock::new(|| {
    let rules: Vec<(String, String)> = vec![
        (concat!(git!(), r"switch\b").to_owned(), "branch changes go through `overbridge checkout <repo> <branch|#pr>`, not `git switch`".to_owned()),
        (
            // `--ours`/`--theirs` take a side of a conflict in a file: no branch changes
            concat!(git!(), r"checkout\b(?![^;&|\n]*\s--(?:ours|theirs)\b)", end!()).to_owned(),
            "branch changes go through `overbridge checkout <repo> <branch|#pr>`; to discard file changes use `git restore <path>` or `git checkout -- <path>`".to_owned(),
        ),
        (r"\bgh\s+pr\s+checkout\b".to_owned(), "use `overbridge checkout <repo> #<number>` so the PR is claimed for this workspace".to_owned()),
        (
            // a loop keyword in command position, a `do` and a `sleep` somewhere (a poll, not a plain loop over items), and a gh read or run after it
            concat!(cmd!(), r"(?:for\s+\S+\s+in|while|until)\b(?=[\s\S]*\bdo\b)(?=[\s\S]*\bsleep\b)[\s\S]*\bgh\s+(?:pr|api|run)\b").to_owned(),
            "do not poll GitHub in a shell loop: push, make sure the PR is open and everything is pushed, then stop and let overbridge's watch take the PR; `overbridge pr checks` reads the checks once".to_owned(),
        ),
        (
            concat!(gh_stack!(), r"checkout\b").to_owned(),
            "use `overbridge checkout <repo> #<pr>`; it claims the whole stack and runs `gh stack checkout` for stacked PRs".to_owned(),
        ),
        (
            concat!(gh_stack!(), r"trunk\b").to_owned(),
            "the trunk is shared across workspaces; stay on stack layers (`gh stack bottom`) or `overbridge release <repo>`".to_owned(),
        ),
        (
            // an allow list: every other subcommand rewrites or deletes stacks across workspaces, or is interactive
            concat!(gh_stack!(), r"(?:-\S*\s+)*(?!(?:init|add|up|down|top|bottom|push|submit|rebase|sync|view)\b)[^\s-]").to_owned(),
            "only `gh stack init/add/up/down/top/bottom/push/submit/rebase/sync/view` are allowed here; ask the user to run other stack commands".to_owned(),
        ),
        (
            concat!(git!(), r"worktree\b(?!\s+list\b)").to_owned(),
            "worktrees are managed by overbridge; `git worktree list` reads them, `overbridge scratch-tree <repo> <rev>` makes a throwaway one, anything else is the user's".to_owned(),
        ),
        (r"\b(?:overbridge|ob|ws)\s+watch\s+(?:wake|toggle)\b".to_owned(), "waking or pausing a watched PR is the user's, from the @prs tab".to_owned()),
        (
            r"\b(?:overbridge|ob|ws)\s+review\s+(?:post|approve|toggle|dismiss)\b".to_owned(),
            "posting, approving and dismissing a review are the user's: hold the feedback with `overbridge review hold` and stop".to_owned(),
        ),
        (
            // unanchored, so `env X=1 ...`, `nohup`, `setsid` and `sh -c '...'` do not hide it; `ob` is the binary itself
            r"\b(?:overbridge|ob|ws)\s+guard\s+(?:apply|reject)\b".to_owned(),
            format!("applying or rejecting a rule change is the user's: propose it with {PROPOSE_CALL} and the user decides"),
        ),
        (r"\b(?:overbridge|ob|ws)\s+admin\b".to_owned(), "an admin workspace is started by the user, not by an agent".to_owned()),
        (
            r"\b(?:overbridge|ob|ws)\s+request\s+(?:approve|deny|revoke|ls|show|grants)\b".to_owned(),
            "approving, denying and listing requests are the user's: ask with `overbridge request --why <reason> -- <argv...>` and wait".to_owned(),
        ),
        (
            concat!(cmd!(), r"(?:overbridge|ws)\s+(?:new|rm|up|claude|send|init|layout|checks|config\s+set|mods\s+(?:install|update|rm))\b").to_owned(),
            "workspace admin commands are for the user, not a workspace Claude".to_owned(),
        ),
        (
            concat!(cmd!(), r#"(?:overbridge|ws)\s+relaunch\b[^;&|\n]*\s['"]?(?:--env\b|--['"]?(?:\s|$))"#).to_owned(),
            "an agent can relaunch only with --no-code-mode and --chrome; --env and agent arguments are for the user".to_owned(),
        ),
    ];

    rules
        .into_iter()
        .map(|(path, reason)| (re(&path, ""), reason))
        .collect()
});

/// The message of the deny that keeps agy out of the `.agents` folder overbridge manages.
pub(crate) const AGENTS_MANAGED: &str = "workspace .agents config is managed by overbridge";

/// Shell rules for agy workspaces only (`AGY_BASH_RULES`). Best effort: the guard's own config lives in `.agents/hooks.json`, which every launch rewrites.
pub(crate) static AGY_BASH_RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (
            re(
                r"\.agents\b[\s\S]*\b(?:hooks|skills)\.json\b|\b(?:hooks|skills)\.json\b[\s\S]*\.agents\b|\bcd\s+\S*\.agents\b",
                "",
            ),
            AGENTS_MANAGED,
        ),
        (
            re(
                concat!(
                    cmd!(),
                    r#"(?:rm|rmdir|mv|cp|ln|chmod|chown|touch|truncate|tee|install|sed\s+-i|perl\s+-p?i)\b[^;&|\n]*(?:^|[\s/'"=])\.agents\b|>\s*['"]?\S*\.agents\b"#
                ),
                "",
            ),
            AGENTS_MANAGED,
        ),
    ]
});

/// What a review environment's agent may not run against GitHub: any `gh` but a read, a `gh api` that writes, and `git push`.
pub(crate) static GH_WRITES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        re(concat!(r"\bgh\s+(?!", gh_reads!(), ")"), ""),
        re(
            r#"\bgh\s+api\b(?=[^;&|\n]*(?:\s(?:-X|--method)[\s=]*['"]?(?:POST|PUT|PATCH|DELETE)\b|\s(?:-f|-F|--field|--raw-field|--input)\b|graphql[^;&|\n]*mutation))"#,
            "i",
        ),
        re(concat!(git!(), r"push\b"), ""),
    ]
});

#[cfg(test)]
mod tests {
    use ob_shellview::js::is_match;
    use rstest::rstest;

    use super::*;

    fn blocked(cmd: &str) -> bool {
        let view = ob_shellview::shell_view(cmd);

        BASH_RULES.iter().any(|(rule, _)| is_match(rule, &view))
    }

    #[rstest]
    #[case::switch("git switch main", true)]
    #[case::switch_with_option("git -C app switch main", true)]
    #[case::checkout("git checkout main", true)]
    #[case::checkout_file("git checkout -- a.ts", false)]
    #[case::checkout_ours("git checkout --ours a.ts", false)]
    #[case::worktree_list("git worktree list", false)]
    #[case::worktree_add("git worktree add x", true)]
    #[case::stack_view("gh stack view", false)]
    #[case::stack_unstack("gh stack unstack", true)]
    #[case::stack_flag_first("gs -R x unstack", true)]
    #[case::stack_trunk("gh stack trunk", true)]
    #[case::poll_loop("while true; do gh pr checks; sleep 5; done", true)]
    #[case::plain_loop("for n in 1 2; do gh pr view $n; done", false)]
    #[case::relaunch_env("overbridge relaunch --env X=1", true)]
    #[case::message_text("git commit -m \"say git switch\"", false)]
    fn the_rules(#[case] cmd: &str, #[case] block: bool) {
        assert_eq!(blocked(cmd), block, "{cmd}");
    }
}
