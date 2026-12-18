//! The ship-ask rule of `check` in `src/guard.ts`.
//!
//! An `AskUserQuestion` that asks whether to ship, push or open the PR is refused, in a
//! workspace that has no PR and is not already waiting for the user's local review. Port of `src/ship-ask.ts` and the `shipAskFor`
//! state read (`hasPr`, `awaitsLocalReview`, `liveMark`, `readHeadSha` of `src/cleanup-mark.ts`).

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_shellview::js::{is_match, re};
use regress::Regex;
use serde_json::{Map, Value};

pub const SHIP_ASK_REASON: &str = "Do not ask whether to ship, push or open the PR: mark the work for the user's local review with the `local_review_ready` tool (`overbridge local-review ready --summary \"<one line>\"`) and end the turn. The sidebar lists it with your summary, and the user reviews it there. Ask with AskUserQuestion only about something else.";

static SHIP_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\b(?:ship(?:ping)?\s+(?:it|this|that|them|the (?:pr|pull request|branch|work|change|changes|fix))\b|(?:open|raise|create|file|submit)\s+(?:a|the|this|that|your|my)?\s*(?:draft\s+)?(?:pr|pull request)\b|push(?:ing)?\s+(?:it|this|that|them|the (?:branch|work|changes|commits))\b|(?:ready|ok|okay|good) to (?:merge|push|ship)\b|\bship(?:\s+(?:now|today))?\s*\?)",
        "i",
    )
});

/// Whether any question's text or header asks to ship (`asksToShip`).
pub fn asks_to_ship(ti: &Map<String, Value>) -> bool {
    ti.get("questions")
        .and_then(Value::as_array)
        .is_some_and(|questions| {
            questions.iter().filter_map(Value::as_object).any(|query| {
                ["question", "header"]
                    .iter()
                    .filter_map(|key| query.get(*key).and_then(Value::as_str))
                    .any(|text| is_match(&SHIP_WORDS, text))
            })
        })
}

fn is_sha(text: &str) -> bool {
    (40..=64).contains(&text.len())
        && text
            .bytes()
            .all(|right| matches!(right, b'0'..=b'9' | b'a'..=b'f'))
}

/// HEAD of the worktree at `wt` from its git files, with no process (`readHeadSha`); `None` when anything is unreadable.
fn read_head_sha(wt: &Path) -> Option<String> {
    let pointer = std::fs::read_to_string(wt.join(".git")).ok()?;
    let gitdir = wt.join(pointer.strip_prefix("gitdir:").unwrap_or(&pointer).trim());
    let head = std::fs::read_to_string(gitdir.join("HEAD")).ok()?;
    let head = head.trim();

    if is_sha(head) {
        return Some(head.to_owned());
    }

    let git_ref = head
        .strip_prefix("ref: ")
        .filter(|rule| !rule.is_empty() && !rule.contains('\n'))?;
    let common = match std::fs::read_to_string(gitdir.join("commondir")) {
        Ok(text) => gitdir.join(text.trim()),
        Err(_) => gitdir.clone(),
    };
    let loose = common.join(git_ref);

    if loose.exists() {
        let sha = std::fs::read_to_string(loose).ok()?;

        return Some(sha.trim().to_owned()).filter(|str_val| is_sha(str_val));
    }

    let packed = std::fs::read_to_string(common.join("packed-refs")).ok()?;
    let suffix = format!(" {git_ref}");
    let line = packed.split('\n').find(|list| list.ends_with(&suffix))?;

    Some(line.split(' ').next()?.to_owned()).filter(|str_val| is_sha(str_val))
}

/// Whether a mark's heads still describe the workspace: every repo it names is at that commit and has no PR (`markLive`).
pub(crate) fn mark_live(
    heads: &Map<String, Value>,
    repos: &Map<String, Value>,
    root: &Path,
    ws: &str,
) -> bool {
    !heads.is_empty()
        && heads.iter().all(|(repo, sha)| {
            repos.get(repo).is_some_and(|ch| {
                ch.get("pr").is_none()
                    && sha.as_str().is_some_and(|sha| {
                        let wt: PathBuf = root.join(ws).join(repo);

                        read_head_sha(&wt).as_deref() == Some(sha)
                    })
            })
        })
}

/// `shipAskFor`: the workspace exists, is not a review or admin one, has no PR and is not awaiting local review. A state that cannot be
/// read gives `false`.
#[must_use]
pub fn ship_ask_for(root: &Path, meta: &Path, ws: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(meta.join("state.json")) else {
        return false;
    };
    let Ok(state) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    let Some(word) = state
        .get("workspaces")
        .and_then(|all| all.get(ws))
        .and_then(Value::as_object)
    else {
        return false;
    };
    let Some(repos) = word.get("repos").and_then(Value::as_object) else {
        return false;
    };

    if word.contains_key("review") || word.contains_key("admin") {
        return false;
    }

    if repos.values().any(|ch| ch.get("pr").is_some()) {
        return false;
    }

    let waiting = word
        .get("localReview")
        .and_then(|found| found.get("heads"))
        .and_then(Value::as_object)
        .is_some_and(|heads| mark_live(heads, repos, root, ws));

    !waiting
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    fn asks(query: &Value) -> bool {
        let input = json!({ "questions": [query] });

        input.as_object().is_some_and(asks_to_ship)
    }

    #[rstest]
    #[case("Should I ship it?", true)]
    #[case("Shall I open a PR now?", true)]
    #[case("ok to merge?", true)]
    #[case("Push the branch?", true)]
    #[case("ship?", true)]
    #[case("Which database should we use?", false)]
    #[case("Is the relationship field required?", false)]
    fn the_question_text_decides(#[case] text: &str, #[case] ship: bool) {
        assert_eq!(asks(&json!({ "question": text })), ship);
        assert_eq!(asks(&json!({ "question": "x", "header": text })), ship);
    }

    #[test]
    fn a_call_with_no_questions_asks_nothing() {
        assert!(!asks_to_ship(&Map::new()));
    }

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    /// A workspace `ws1` with one repo `app` whose worktree HEAD is `SHA`, and a state with `ws1` as `w`.
    fn world(word: &Value) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = dir.path().to_path_buf();
        let meta = root.join(".overbridge");
        let wt = root.join("ws1").join("app");

        std::fs::create_dir_all(&meta).unwrap_or_else(|err| panic!("{err}"));
        std::fs::create_dir_all(&wt).unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(wt.join(".git"), "gitdir: .gitdata\n").unwrap_or_else(|err| panic!("{err}"));
        std::fs::create_dir_all(wt.join(".gitdata")).unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(wt.join(".gitdata").join("HEAD"), format!("{SHA}\n"))
            .unwrap_or_else(|err| panic!("{err}"));

        let lib = root.join("ws1").join("lib");

        std::fs::create_dir_all(lib.join(".gitdata")).unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(lib.join(".git"), "gitdir: .gitdata\n")
            .unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(lib.join(".gitdata").join("HEAD"), format!("{SHA}\n"))
            .unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(
            meta.join("state.json"),
            json!({ "workspaces": { "ws1": word } }).to_string(),
        )
        .unwrap_or_else(|err| panic!("{err}"));

        (dir, root, meta)
    }

    #[rstest]
    #[case::plain(json!({ "repos": { "app": {} } }), true)]
    #[case::has_a_pr(json!({ "repos": { "app": { "pr": 3 } } }), false)]
    #[case::review(json!({ "repos": { "app": {} }, "review": {} }), false)]
    #[case::admin(json!({ "repos": { "app": {} }, "admin": {} }), false)]
    #[case::awaiting_review(json!({ "repos": { "app": {} }, "localReview": { "heads": { "app": SHA } } }), false)]
    #[case::review_mark_gone_stale(json!({ "repos": { "app": {} }, "localReview": { "heads": { "app": "f".repeat(40) } } }), true)]
    #[case::review_mark_with_a_pr(json!({ "repos": { "app": { "pr": 1 } }, "localReview": { "heads": { "app": SHA } } }), false)]
    #[case::review_mark_with_no_heads(json!({ "repos": { "app": {} }, "localReview": { "heads": {} } }), true)]
    #[case::no_repos(json!({}), false)]
    #[case::one_of_two_repos_moved(json!({ "repos": { "app": {}, "lib": {} }, "localReview": { "heads": { "app": SHA, "lib": "f".repeat(40) } } }), true)]
    #[case::both_repos_still_there(json!({ "repos": { "app": {}, "lib": {} }, "localReview": { "heads": { "app": SHA, "lib": SHA } } }), false)]
    fn the_state_decides(#[case] word: Value, #[case] ask: bool) {
        let (_dir, root, meta) = world(&word);

        assert_eq!(ship_ask_for(&root, &meta, "ws1"), ask);
    }

    #[test]
    fn no_state_or_no_workspace_asks_nothing() {
        let (_dir, root, meta) = world(&json!({ "repos": {} }));

        assert!(!ship_ask_for(&root, &meta, "ws2"));
        assert!(!ship_ask_for(&root, &root.join("nowhere"), "ws1"));
    }

    #[test]
    fn a_head_comes_from_a_ref_loose_or_packed() {
        let (_dir, root, _meta) = world(&json!({}));
        let wt = root.join("ws1").join("app");
        let git = wt.join(".gitdata");

        std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n")
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(read_head_sha(&wt), None);

        std::fs::write(
            git.join("packed-refs"),
            format!("# pack\n{SHA} refs/heads/main\n"),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(read_head_sha(&wt).as_deref(), Some(SHA));

        let loose = "abcdef0123456789abcdef0123456789abcdef01";

        std::fs::create_dir_all(git.join("refs/heads")).unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(git.join("refs/heads/main"), format!("{loose}\n"))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(read_head_sha(&wt).as_deref(), Some(loose));
    }
}
