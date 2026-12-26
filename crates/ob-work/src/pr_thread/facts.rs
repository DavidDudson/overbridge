//! What a review thread is, read from GitHub's answer, and who may act on it: the pure half of `pr reply|resolve`.

use std::collections::BTreeSet;

use serde_json::Value;

/// Ends every reply this command posts, so a later run can tell it from something the user typed with the same login.
pub(super) const REPLY_MARKER: &str = "<!-- overbridge:audited-reply -->";

/// One comment of a thread: who wrote it, GitHub's `__typename` of them, and whether this command posted it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Comment {
    pub login: String,
    pub kind: String,
    pub ours: bool,
}

/// A review thread and the PR it is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Thread {
    pub id: String,
    pub resolved: bool,
    pub slug: String,
    pub pr: u64,
    pub head_ref: String,
    /// The PR's head lives in a fork (or GitHub did not say it does not).
    pub fork: bool,
    /// Who `gh` is signed in as: the replies this command made are theirs.
    pub viewer: String,
    pub comments: Vec<Comment>,
    /// More comments exist than were read.
    pub truncated: bool,
}

/// What a workspace holds, for matching a thread to it: a repo's slug and the PRs and branches its claim covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub slug: String,
    pub prs: BTreeSet<u64>,
    pub branches: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Reply,
    Resolve,
}

pub(super) fn unclaimed(thread: &Thread, held: &[Held]) -> Option<String> {
    let claimed = held.iter().any(|each| {
        each.slug.eq_ignore_ascii_case(&thread.slug)
            && (each.prs.contains(&thread.pr)
                || (!thread.fork && each.branches.contains(&thread.head_ref)))
    });

    (!claimed).then(|| {
        format!(
            "{}#{} is not a PR this workspace claims",
            thread.slug, thread.pr
        )
    })
}

/// Why `op` on this thread is refused, or none when it is allowed.
pub(super) fn refusal(thread: &Thread, held: &[Held], op: Op) -> Option<String> {
    if let Some(why) = unclaimed(thread, held) {
        return Some(why);
    }
    let first = thread.comments.first().filter(|_| !thread.truncated);

    let Some(first) = first else {
        return Some("could not read the whole thread. Refusing".to_owned());
    };

    if first.kind != "Bot" {
        return Some(format!(
            "the thread was opened by {}, not a bot. Answer it yourself or ask the user",
            or_word(&first.login, "someone")
        ));
    }
    // the signed-in user's own comments count as a person's unless this command posted them: the user may have asked a question in the thread
    let other = thread
        .comments
        .iter()
        .find(|each| each.kind != "Bot" && !(each.ours && each.login == thread.viewer));

    if let Some(other) = other {
        return Some(format!(
            "{} wrote in this thread. Only the user answers and resolves a human thread",
            or_word(&other.login, "a person")
        ));
    }

    (op == Op::Resolve && thread.resolved).then(|| "already resolved".to_owned())
}

const fn or_word<'a>(login: &'a str, word: &'a str) -> &'a str {
    if login.is_empty() { word } else { login }
}

fn text_of<'a>(from: &'a Value, key: &str) -> Option<&'a str> {
    from.get(key).and_then(Value::as_str)
}

fn object_of<'a>(from: &'a Value, key: &str) -> Option<&'a Value> {
    from.get(key).filter(|inner| inner.is_object())
}

fn comment_from(node: &Value) -> Comment {
    let author = object_of(node, "author");
    let body = text_of(node, "body").unwrap_or_default();

    Comment {
        login: author
            .and_then(|who| text_of(who, "login"))
            .unwrap_or_default()
            .to_owned(),
        kind: author
            .and_then(|who| text_of(who, "__typename"))
            .unwrap_or_default()
            .to_owned(),
        ours: body.trim_end().ends_with(REPLY_MARKER),
    }
}

/// The thread in a parsed GraphQL answer, or none when the node is not a review thread.
pub(super) fn thread_from(parsed: &Value) -> Option<Thread> {
    let data = object_of(parsed, "data")?;
    let node = object_of(data, "node")?;
    let pull = object_of(node, "pullRequest")?;
    let comments = object_of(node, "comments")?;
    let slug = object_of(pull, "repository")
        .and_then(|repo| text_of(repo, "nameWithOwner"))
        .filter(|text| !text.is_empty())?;
    let viewer = object_of(data, "viewer")
        .and_then(|who| text_of(who, "login"))
        .filter(|text| !text.is_empty())?;
    let id = text_of(node, "id").filter(|text| !text.is_empty())?;
    let list = comments.get("nodes").and_then(Value::as_array)?;

    if text_of(node, "__typename") != Some("PullRequestReviewThread") {
        return None;
    }
    let total = comments.get("totalCount").and_then(Value::as_f64);

    Some(Thread {
        id: id.to_owned(),
        resolved: node.get("isResolved") == Some(&Value::Bool(true)),
        slug: slug.to_owned(),
        pr: pull.get("number").and_then(Value::as_u64).unwrap_or(0),
        head_ref: text_of(pull, "headRefName").unwrap_or_default().to_owned(),
        fork: pull.get("isCrossRepository") != Some(&Value::Bool(false)),
        viewer: viewer.to_owned(),
        comments: list.iter().map(comment_from).collect(),
        truncated: total
            .is_none_or(|count| count > f64::from(u32::try_from(list.len()).unwrap_or(u32::MAX))),
    })
}
