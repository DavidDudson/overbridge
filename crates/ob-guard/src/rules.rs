//! Regex rules over a command's shell view, for Bash commands and a review environment's GitHub writes.

use std::sync::LazyLock;

use ob_shellview::js::re;
use regress::Regex;

use crate::tools::PROPOSE_CALL;

/// `git`, optionally followed by global options like `-C dir` or `--no-pager`.
macro_rules! git {
    () => {
        r#"\bgit(?:\s+(?:-[cC]\s+(?:"[^"]*"|'[^']*'|[^\s"'])+|--?[\w.-]+(?:=\S+)?))*\s+"#
    };
}

/// Command position: start of line, or after a separator, subshell or backtick; optional path prefix.
macro_rules! cmd {
    () => {
        r"(?:^|[;&|(\x60\n])\s*(?:(?:env|command|nohup|setsid|exec|time)\s+(?:-\S+\s+)*|\w+=\S*\s+)*(?:\S*/)?"
    };
}

macro_rules! gh_repo {
    () => {
        r"(?:(?:-R|--repo)(?:\s+|=)?\S+\s+)*"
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

pub(crate) const REVIEW_BLOCK: &str = "this is a review environment. Do not post, push or change anything on GitHub. Hold the feedback with `overbridge review hold`. The user posts it";

/// Checked in order.
pub(crate) static BASH_RULES: LazyLock<Vec<(Regex, String)>> = LazyLock::new(|| {
    let rules: Vec<(String, String)> = vec![
        (concat!(git!(), r"switch\b").to_owned(), "branch changes go through `overbridge checkout <repo> <branch|#pr>`, not `git switch`".to_owned()),
        (
            // `--ours`/`--theirs` take a side of a conflicted file: no branch change
            concat!(git!(), r"checkout\b(?![^;&|\n]*\s--(?:ours|theirs)\b)", end!()).to_owned(),
            "branch changes go through `overbridge checkout <repo> <branch|#pr>`. To discard file changes use `git restore <path>` or `git checkout -- <path>`".to_owned(),
        ),
        (concat!(r"\bgh\s+", gh_repo!(), r"pr\s+", gh_repo!(), r"checkout\b").to_owned(), "use `overbridge checkout <repo> #<number>` so the PR is claimed for this workspace".to_owned()),
        (
            // a poll: a loop keyword in command position, a `do` and a `sleep`, then a gh read or run
            concat!(cmd!(), r"(?:for\s+\S+\s+in|while|until)\b(?=[\s\S]*\bdo\b)(?=[\s\S]*\bsleep\b)[\s\S]*\bgh\s+(?:pr|api|run)\b").to_owned(),
            "do not poll GitHub in a shell loop. Push, make sure the PR is open and everything is pushed, then stop: overbridge's watch takes the PR. `overbridge pr checks` reads the checks once".to_owned(),
        ),
        (
            concat!(gh_stack!(), r"checkout\b").to_owned(),
            "use `overbridge checkout <repo> #<pr>`. It claims the whole stack and runs `gh stack checkout` for stacked PRs".to_owned(),
        ),
        (
            concat!(gh_stack!(), r"trunk\b").to_owned(),
            "the trunk is shared across workspaces. Stay on stack layers (`gh stack bottom`) or `overbridge release <repo>`".to_owned(),
        ),
        (
            // allow list: every other subcommand rewrites or deletes stacks across workspaces, or is interactive
            concat!(gh_stack!(), r"(?:-\S*\s+)*(?!(?:init|add|up|down|top|bottom|push|submit|rebase|sync|view)\b)[^\s-]").to_owned(),
            "only `gh stack init/add/up/down/top/bottom/push/submit/rebase/sync/view` are allowed here. Ask the user to run other stack commands".to_owned(),
        ),
        (
            concat!(git!(), r"worktree\b(?!\s+list\b)").to_owned(),
            "overbridge manages worktrees. `git worktree list` reads them, and `overbridge scratch-tree <repo> <rev>` makes a throwaway one. Anything else is the user's".to_owned(),
        ),
        (r"\b(?:overbridge|ob|ws)\s+watch\s+(?:wake|toggle)\b".to_owned(), "waking or pausing a watched PR is the user's, from the @prs tab".to_owned()),
        (
            r"\b(?:overbridge|ob|ws)\s+review\s+(?:post|approve|toggle|dismiss|draft)\b".to_owned(),
            "posting, approving and dismissing a review are the user's: hold the feedback with `overbridge review hold` and stop".to_owned(),
        ),
        (
            r"\b(?:overbridge|ob|ws)\s+review\s+ask\b".to_owned(),
            "asking about a change is the user's, from the Reviews screen: answer a question with `overbridge review answer`".to_owned(),
        ),
        (
            r"\b(?:overbridge|ob|ws)\s+review\s+summary\b[^;&|]*\s--write\b".to_owned(),
            "asking for the overall comment is the user's: answer a request with `overbridge review summary --body`".to_owned(),
        ),
        (
            // unanchored, so `env X=1 ...`, `nohup`, `setsid` and `sh -c '...'` do not hide it; `ob` is the binary itself
            r"\b(?:overbridge|ob|ws)\s+guard\s+(?:apply|reject)\b".to_owned(),
            format!("applying or rejecting a rule change is the user's: propose it with {PROPOSE_CALL} and the user decides. When config.yml is read-only, ask the user to change the source that generates it instead"),
        ),
        (
            r"\b(?:overbridge|ob|ws)\s+override\s+(?:set|reset)\b".to_owned(),
            "overriding a workspace's agent-risk settings is the user's: ask them to do it from the PR header or their own shell".to_owned(),
        ),
        (
            r"\b(?:overbridge|ob|ws)\s+propose-ui\b".to_owned(),
            "deciding a proposal is the user's: submit it and call `propose_review`".to_owned(),
        ),
        (r"\b(?:overbridge|ob|ws)\s+admin\b".to_owned(), "an admin workspace is started by the user, not by an agent".to_owned()),
        (
            concat!(cmd!(), r"(?:overbridge|ob|ws)\s+restart\b").to_owned(),
            "a finished workspace is started again by the user, not by an agent".to_owned(),
        ),
        (
            concat!(cmd!(), r"(?:overbridge|ob|ws)\s+start\b[^;&|\n]*--local-dir\b").to_owned(),
            "a local-dir workspace needs the user's approval: ask with `overbridge request --why <reason> -- overbridge start ... --local-dir`".to_owned(),
        ),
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

/// A bare `overbridge` is `up`, which only the user runs.
pub(crate) static BARE_UP: LazyLock<Regex> = LazyLock::new(|| {
    re(
        concat!(cmd!(), r"(?:overbridge|ws)[ \t]*(?=$|[;&|)\n\x60])"),
        "",
    )
});

/// A review environment's agent may not run any `gh` but a read, a `gh api` that writes, or `git push`.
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
    #[case::bare("overbridge", true)]
    #[case::alias_in_a_list("ws; ls", true)]
    #[case::by_path("./bin/overbridge && true", true)]
    #[case::with_a_command("overbridge status", false)]
    #[case::an_argument("rg overbridge", false)]
    fn a_bare_overbridge_reads_as_up(#[case] cmd: &str, #[case] bare: bool) {
        assert_eq!(
            is_match(&BARE_UP, &ob_shellview::shell_view(cmd)),
            bare,
            "{cmd}"
        );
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
