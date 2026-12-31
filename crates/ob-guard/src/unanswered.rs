//! A question the user has not answered: it timed out, or was asked in plain text. Until it is answered nothing ships.

use std::path::{Path, PathBuf};

use ob_shellview::{Invocation, command_invocations};
use serde_json::{Map, Value};

use crate::gh_write::{gh_call, without_repo};

pub const UNANSWERED_REASON: &str = "The user has not answered your question, so nothing ships: no commit, push, PR or local-review mark. Do not assume an answer. Ask again with the AskUserQuestion tool and wait. Work that does not depend on the answer may go on.";

const SHIP_TOOLS: [&str; 4] = [
    "mcp__overbridge__gh_pr_create",
    "mcp__overbridge__gh_pr_merge",
    "mcp__overbridge__gh_pr_ready",
    "mcp__overbridge__local_review_ready",
];

/// Git's own options whose next word is their value.
const GIT_VALUE_OPTIONS: [&str; 6] = [
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--config-env",
];

/// Written by the hook, read by the guard.
#[must_use]
pub fn marker(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.unanswered"))
}

/// Mark `ws` as waiting on an answer.
///
/// # Errors
/// The marker cannot be written.
pub fn set(meta: &Path, ws: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(meta.join("agent"))?;
    std::fs::write(marker(meta, ws), "")
}

/// The user answered, or typed a new prompt.
pub fn clear(meta: &Path, ws: &str) {
    drop(std::fs::remove_file(marker(meta, ws)));
}

/// Why this call is refused while `ws` has an unanswered question, if it is.
#[must_use]
pub fn refusal(
    tool: &str,
    input: Option<&Map<String, Value>>,
    meta: &Path,
    ws: &str,
) -> Option<&'static str> {
    (ships(tool, input) && marker(meta, ws).exists()).then_some(UNANSWERED_REASON)
}

fn ships(tool: &str, input: Option<&Map<String, Value>>) -> bool {
    if !matches!(tool, "Bash" | "Monitor") {
        return SHIP_TOOLS.contains(&tool);
    }

    input
        .and_then(|input| input.get("command"))
        .and_then(Value::as_str)
        .is_some_and(command_ships)
}

fn command_ships(command: &str) -> bool {
    command_invocations(command).iter().any(invocation_ships)
}

fn invocation_ships(call: &Invocation) -> bool {
    match call.program.as_str() {
        "git" => matches!(git_subcommand(&call.args), Some("commit" | "push")),
        "gh" => gh_ships(&call.args),
        "overbridge" | "ws" | "ob" => match call.args.as_slice() {
            [review, ready, ..] if review == "local-review" => ready == "ready",
            [check, rest @ ..] if matches!(check.as_str(), "check" | "shell") => rest
                .iter()
                .skip_while(|word| *word != "--")
                .skip(1)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .split_first()
                .is_some_and(|(program, args)| {
                    command_ships(&format!("{program} {}", args.join(" ")))
                }),
            [gh, rest @ ..] if gh == "gh" => {
                let words: Vec<String> = without_repo(rest).map(str::to_owned).collect();

                gh_ships(&words)
            }
            _ => false,
        },
        _ => false,
    }
}

fn gh_ships(args: &[String]) -> bool {
    let words: Vec<&str> = without_repo(args).collect();

    match words.as_slice() {
        ["pr", "create" | "ready" | "merge", ..]
        | ["stack", "push" | "submit" | "sync" | "link", ..] => true,
        ["api", rest @ ..] => {
            rest.iter().any(|word| {
                ["pulls", "graphql", "merges"]
                    .iter()
                    .any(|part| word.contains(part))
            }) && gh_call(args).is_some()
        }
        _ => false,
    }
}

/// The first word past git's own options.
fn git_subcommand(args: &[String]) -> Option<&str> {
    args.iter()
        .scan(false, |value, word| {
            let skip = std::mem::replace(value, GIT_VALUE_OPTIONS.contains(&word.as_str()));

            Some((!skip && !word.starts_with('-')).then_some(word.as_str()))
        })
        .flatten()
        .next()
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::commit("git commit -m x", true)]
    #[case::push_elsewhere("git -C app -c a.b=c push origin x", true)]
    #[case::after_a_chain("cargo fmt && git push", true)]
    #[case::pr("gh pr create --fill", true)]
    #[case::own_merge("overbridge gh pr merge --squash", true)]
    #[case::stack("gh stack push", true)]
    #[case::review_mark("overbridge local-review ready --summary x", true)]
    #[case::git_dir("git --git-dir .git push", true)]
    #[case::stack_sync("gh stack sync", true)]
    #[case::queued("overbridge check app -- git push", true)]
    #[case::repo_first("overbridge gh -R o/r pr create --fill", true)]
    #[case::api_merge("overbridge gh api -X PUT repos/o/r/pulls/1/merge", true)]
    #[case::api_read("overbridge gh api repos/o/r/pulls/1", false)]
    #[case::queued_test("overbridge check app -- cargo test", false)]
    #[case::status("git status", false)]
    #[case::named_like_it("git log --grep push", false)]
    #[case::pr_read("gh pr view 1", false)]
    fn a_command_that_ships(#[case] command: &str, #[case] want: bool) {
        let input = json!({ "command": command });

        assert_eq!(ships("Bash", input.as_object()), want);
    }

    #[test]
    fn only_a_marked_workspace_is_refused() {
        let meta = tempfile::tempdir().unwrap();
        let tool = "mcp__overbridge__gh_pr_create";

        assert_eq!(refusal(tool, None, meta.path(), "w"), None);
        set(meta.path(), "w").unwrap();
        assert_eq!(
            refusal(tool, None, meta.path(), "w"),
            Some(UNANSWERED_REASON)
        );
        assert_eq!(refusal("Edit", None, meta.path(), "w"), None);
        clear(meta.path(), "w");
        assert_eq!(refusal(tool, None, meta.path(), "w"), None);
    }
}
