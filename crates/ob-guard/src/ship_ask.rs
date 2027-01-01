//! The ship-ask rule.
//!
//! An `AskUserQuestion` asking to ship, push or open the PR is refused in a workspace with no PR and no pending local review.
use ob_shellview::Vocabulary;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_proto::state_view::{self, StateError, Workspaces};
use ob_shellview::js::{is_match, re};
use regress::Regex;
use serde_json::{Map, Value};

pub const SHIP_ASK_REASON: &str = "Do not ask whether to ship, push or open the PR. Mark the work for the user's local review with the `local_review_ready` tool (`overbridge local-review ready --summary \"<one line>\"`) and end the turn. The user reviews it in the sidebar, which lists your summary. Use AskUserQuestion only for something else.";

pub const SHIP_DIRECT_REASON: &str = "Do not ask whether to ship, push or open the PR. This workspace needs no local review: commit and ship it with the `ship-pr` skill. Use AskUserQuestion only for something else.";

#[must_use]
pub fn needs_review(root: &Path, meta: &Path, ws: &str, vocabulary: Vocabulary) -> bool {
    // a damaged state may hide a repo that wants the review; `claimed` callers report why
    claimed(meta, ws).map_or(true, |repos| {
        ob_config::needs_local_review(root, Some(ws), repos, vocabulary)
    })
}

/// The repos `ws` claims.
///
/// # Errors
/// `state.json` cannot be read or is malformed on the way to the claims.
pub fn claimed(meta: &Path, ws: &str) -> Result<Vec<String>, StateError> {
    let Some(state) = state_view::read(std::fs::read_to_string(meta.join("state.json")))? else {
        return Ok(Vec::new());
    };
    let Some(record) = Workspaces::of(&state)?.record(ws)? else {
        return Ok(Vec::new());
    };

    Ok(record
        .claims()?
        .into_iter()
        .map(|claim| claim.repo().to_owned())
        .collect())
}

static SHIP_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\b(?:ship(?:ping)?\s+(?:it|this|that|them|the (?:pr|pull request|branch|work|change|changes|fix))\b|(?:open|raise|create|file|submit)\s+(?:a|the|this|that|your|my)?\s*(?:draft\s+)?(?:pr|pull request)\b|push(?:ing)?\s+(?:it|this|that|them|the (?:branch|work|changes|commits))\b|(?:ready|ok|okay|good) to (?:merge|push|ship)\b|\bship(?:\s+(?:now|today))?\s*\?)",
        "i",
    )
});

/// An offer of the agent's own to ship, as opposed to a question that only mentions shipping.
static SHIP_OFFER: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?:want me to|do you want me to|would you like me to|shall i|should i|ready to|let me know (?:if|when) (?:you want me )?to|say the word and i(?:'ll| will))\s+(?:go ahead and |now )?(?:ship|push|commit|(?:open|raise|create|submit) (?:a |the )?(?:pr|pull request)|merge (?:it|this|the pr))\b",
        "i",
    )
});

/// Whether all `text` asks is to ship: each sentence ending in `?` offers to, or with none, `text` offers to.
#[must_use]
pub fn offers_ship(text: &str) -> bool {
    let mut questions = text
        .split_inclusive(['.', '?', '!', '\n'])
        .filter(|sentence| sentence.trim_end().ends_with('?'))
        .peekable();

    if questions.peek().is_none() {
        return is_match(&SHIP_OFFER, text);
    }

    questions.all(|sentence| {
        let start = sentence.trim_start_matches(|first: char| !first.is_alphanumeric());

        SHIP_OFFER
            .find(start)
            .is_some_and(|found| found.start() == 0)
    })
}

#[cfg(test)]
mod offer_tests {
    use rstest::rstest;

    use super::offers_ship;

    #[rstest]
    #[case::offer("Want me to ship it?", true)]
    #[case::after_a_report("Done. Should I open a PR?", true)]
    #[case::no_mark("Say the word and I'll push.", true)]
    #[case::before_shipping("Should I drop the column before I push it?", false)]
    #[case::which("Which schema should I use before I open a PR?", false)]
    #[case::two("Should I rename the table? Want me to ship it?", false)]
    #[case::merge_data("Should I merge the two tables?", false)]
    fn only_a_pure_offer(#[case] text: &str, #[case] want: bool) {
        assert_eq!(offers_ship(text), want);
    }
}

/// Any question's text or header.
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

fn git_dir(wt: &Path) -> Option<PathBuf> {
    let dot = wt.join(".git");

    if dot.is_dir() {
        return Some(dot);
    }
    let pointer = std::fs::read_to_string(dot).ok()?;

    Some(wt.join(pointer.strip_prefix("gitdir:").unwrap_or(&pointer).trim()))
}

/// The git directory every worktree of `wt`'s repo shares, from the git files.
pub(crate) fn common_dir(wt: &Path) -> Option<PathBuf> {
    let gitdir = git_dir(wt)?;

    Some(
        std::fs::read_to_string(gitdir.join("commondir"))
            .map_or_else(|_| gitdir.clone(), |text| gitdir.join(text.trim())),
    )
}

/// From the git files, with no process.
fn read_head_sha(wt: &Path) -> Option<String> {
    let gitdir = git_dir(wt)?;
    let head = std::fs::read_to_string(gitdir.join("HEAD")).ok()?;
    let head = head.trim();

    if is_sha(head) {
        return Some(head.to_owned());
    }

    let git_ref = head
        .strip_prefix("ref: ")
        .filter(|rule| !rule.is_empty() && !rule.contains('\n'))?;
    let common = common_dir(wt)?;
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

/// Every repo the mark names is at that commit and has no PR.
#[must_use]
pub fn mark_live(
    heads: &Map<String, Value>,
    repos: &Map<String, Value>,
    root: &Path,
    ws: &str,
) -> bool {
    (!heads.is_empty() || repos.is_empty())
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

/// The workspace exists, is not a review or admin one, has no PR and no pending local review. An unreadable state gives `false`.
#[must_use]
pub fn applies(root: &Path, meta: &Path, ws: &str) -> bool {
    let Ok(Some(state)) = state_view::read(std::fs::read_to_string(meta.join("state.json"))) else {
        return false;
    };
    let Ok(Some(record)) = Workspaces::of(&state).and_then(|all| all.record(ws)) else {
        return false;
    };
    let Ok(claims) = record.claims() else {
        return false;
    };
    let word = record.fields();
    let Some(repos) = word.get("repos").and_then(Value::as_object) else {
        return false;
    };

    if record.has("review") || record.has("admin") || claims.iter().any(|claim| claim.has("pr")) {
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
    fn a_damaged_claim_wants_the_local_review() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(
            dir.path().join("state.json"),
            r#"{"workspaces":{"ws1":{"repos":{"app":null}}}}"#,
        )
        .unwrap_or_else(|err| panic!("{err}"));

        assert!(needs_review(
            dir.path(),
            dir.path(),
            "ws1",
            ob_provider_all::PROVIDERS.vocabulary()
        ));
    }

    #[test]
    fn a_call_with_no_questions_asks_nothing() {
        assert!(!asks_to_ship(&Map::new()));
    }

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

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

        assert_eq!(applies(&root, &meta, "ws1"), ask);
    }

    #[test]
    fn no_state_or_no_workspace_asks_nothing() {
        let (_dir, root, meta) = world(&json!({ "repos": {} }));

        assert!(!applies(&root, &meta, "ws2"));
        assert!(!applies(&root, &root.join("nowhere"), "ws1"));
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
