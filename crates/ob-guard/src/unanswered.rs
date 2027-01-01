//! A question the user has not answered: it timed out, or was asked in plain text. Until it is answered nothing ships.

use ob_shellview::Vocabulary;
use std::fs::File;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};

use ob_shellview::{Invocation, command_invocations};
use serde_json::{Map, Value};

use crate::gh_write::{gh_call, without_repo};

pub const UNANSWERED_REASON: &str = "The user has not answered your question, so nothing ships: no commit, push, PR or local-review mark. Do not assume an answer. Ask again with the AskUserQuestion tool and wait. Work that does not depend on the answer may go on.";

const SHIP_TOOLS: [&str; 5] = [
    "mcp__overbridge__gh_pr_create",
    "mcp__overbridge__gh_pr_merge",
    "mcp__overbridge__gh_pr_ready",
    "mcp__overbridge__gh_stack_submit",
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

/// A prompt arrived on a marked workspace. A scheduled firing looks like a typed prompt until the transcript
/// records the turn, so its id is kept and [`held`] decides later.
///
/// # Errors
/// The marker cannot be written.
pub fn prompted(meta: &Path, ws: &str, prompt_id: &str) -> std::io::Result<()> {
    std::fs::write(marker(meta, ws), prompt_id)
}

/// Whether `ws` still waits on an answer. A mark whose prompt the transcript shows the user sent is removed;
/// one the transcript cannot place stays.
#[must_use]
pub fn held(meta: &Path, ws: &str, transcript: Option<&str>) -> bool {
    let Ok(prompt_id) = std::fs::read_to_string(marker(meta, ws)) else {
        return false;
    };
    let origin = transcript
        .filter(|_| !prompt_id.is_empty())
        .and_then(|path| scheduled(path, &prompt_id));

    match origin {
        Some(true) => drop(set(meta, ws)),
        Some(false) => clear(meta, ws),
        None => {}
    }

    origin != Some(false)
}

/// Whether the turn `prompt_id` began with a scheduled prompt; `None` when the transcript does not hold it.
fn scheduled(transcript: &str, prompt_id: &str) -> Option<bool> {
    BufReader::new(File::open(transcript).ok()?)
        .lines()
        .map_while(Result::ok)
        .filter(|line| line.contains(prompt_id))
        .find_map(|line| {
            let record: Value = serde_json::from_str(&line).ok()?;
            let field = |key| record.get(key).and_then(Value::as_str);

            (field("type") == Some("user") && field("promptId") == Some(prompt_id))
                .then(|| field("turnOrigin") == Some("scheduled"))
        })
}

/// The user answered, or sent word from overbridge.
pub fn clear(meta: &Path, ws: &str) {
    drop(std::fs::remove_file(marker(meta, ws)));
}

/// Why this call is refused while `ws` has an unanswered question, if it is.
#[must_use]
pub fn refusal(
    (tool, input): (&str, Option<&Map<String, Value>>),
    meta: &Path,
    ws: &str,
    transcript: Option<&str>,
    vocabulary: Vocabulary,
) -> Option<&'static str> {
    (ships(tool, input, vocabulary) && held(meta, ws, transcript)).then_some(UNANSWERED_REASON)
}

fn ships(tool: &str, input: Option<&Map<String, Value>>, vocabulary: Vocabulary) -> bool {
    if !matches!(tool, "Bash" | "Monitor") {
        return SHIP_TOOLS.contains(&tool);
    }

    input
        .and_then(|input| input.get("command"))
        .and_then(Value::as_str)
        .is_some_and(|command| command_ships(command, vocabulary))
}

fn command_ships(command: &str, vocabulary: Vocabulary) -> bool {
    command_invocations(command, vocabulary)
        .iter()
        .any(|call| invocation_ships(call, vocabulary))
}

fn invocation_ships(call: &Invocation, vocabulary: Vocabulary) -> bool {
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
                    command_ships(&format!("{program} {}", args.join(" ")), vocabulary)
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
    const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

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

        assert_eq!(ships("Bash", input.as_object(), WORDS), want);
    }

    #[rstest]
    #[case::typed(r#"{"type":"user","promptId":"p1","turnOrigin":"human"}"#, false)]
    #[case::scheduled(r#"{"type":"user","promptId":"p1","turnOrigin":"scheduled"}"#, true)]
    #[case::not_written_yet(r#"{"type":"user","promptId":"p0"}"#, true)]
    fn a_prompt_answers_only_when_the_user_sent_it(#[case] line: &str, #[case] want: bool) {
        let meta = tempfile::tempdir().unwrap();
        let transcript = meta.path().join("t.jsonl");
        std::fs::write(&transcript, format!("{line}\n")).unwrap();
        set(meta.path(), "w").unwrap();
        prompted(meta.path(), "w", "p1").unwrap();

        assert_eq!(held(meta.path(), "w", transcript.to_str()), want);
    }

    #[test]
    fn only_a_marked_workspace_is_refused() {
        let meta = tempfile::tempdir().unwrap();
        let tool = "mcp__overbridge__gh_pr_create";

        assert_eq!(refusal((tool, None), meta.path(), "w", None, WORDS), None);
        set(meta.path(), "w").unwrap();
        assert_eq!(
            refusal((tool, None), meta.path(), "w", None, WORDS),
            Some(UNANSWERED_REASON)
        );
        assert_eq!(refusal(("Edit", None), meta.path(), "w", None, WORDS), None);
        clear(meta.path(), "w");
        assert_eq!(refusal((tool, None), meta.path(), "w", None, WORDS), None);
    }
}
