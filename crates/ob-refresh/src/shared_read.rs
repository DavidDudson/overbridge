//! The reads `top refresh` takes from obd's shared caches instead of spawning `gh`.

use std::collections::BTreeMap;

use serde_json::{Value, json};

/// A server's status and body.
type Answer = Option<(u16, String)>;

/// The server calls a shared read makes; none answers when no server runs.
#[derive(Clone, Copy)]
pub struct Shared<'a> {
    pub get: &'a dyn Fn(&str) -> Answer,
    pub post: &'a dyn Fn(&str, &str) -> Answer,
}

impl Shared<'_> {
    /// Every read goes to GitHub directly.
    pub const NONE: Shared<'static> = Shared {
        get: &|_: &str| None,
        post: &|_: &str, _: &str| None,
    };
}

impl std::fmt::Debug for Shared<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Shared").finish_non_exhaustive()
    }
}

/// The views of a repo's PRs through one `GET /pr-checks`. `Some(None)` is a PR the server could not
/// read (or GitHub does not have), which `gh` must not be asked for either; a number left out is one
/// to read with `gh`.
pub(crate) fn pr_views(
    shared: Shared<'_>,
    slug: &str,
    numbers: &[u64],
    force: bool,
) -> BTreeMap<u64, Option<Value>> {
    let list: Vec<String> = numbers.iter().map(u64::to_string).collect();
    let force = if force { "&force=1" } else { "" };
    let path = format!(
        "/pr-checks?repo={}&prs={}{force}",
        slug.replace('/', "%2F"),
        list.join(",")
    );
    let Some((status, body)) = (shared.get)(&path) else {
        return BTreeMap::new();
    };

    match status {
        // the call failed or is paused: asking `gh` would spend the same budget
        502 => numbers.iter().map(|number| (*number, None)).collect(),
        200 => {
            let reply: Value = serde_json::from_str(&body).unwrap_or_default();

            numbers
                .iter()
                .filter_map(|number| {
                    let view = reply.get("prs")?.get(number.to_string())?.get("view")?;

                    Some((*number, view.is_object().then(|| view.clone())))
                })
                .collect()
        }
        _ => BTreeMap::new(),
    }
}

const STALE_MS: u64 = 24 * 60 * 60 * 1000;

/// An issue or PR as the item store holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub title: String,
    pub state: String,
    pub url: String,
    pub pull: bool,
    pub labels: Vec<String>,
    /// The first assignee's login.
    pub assignee: Option<String>,
    /// Its parent issue's `owner/name` and number.
    pub parent: Option<(String, u64)>,
    /// Held longer than a day, so its changeable fields may be wrong.
    pub stale: bool,
}

/// The strings of a label list.
fn names(labels: Option<&Value>) -> Vec<String> {
    labels
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// What the item store says of one number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Found(Box<Issue>),
    /// GitHub has none, or the server could not read it.
    Unread,
    /// No server answered: read it with `gh`.
    Unserved,
}

/// One item through `POST /gh/read`; `fresh` reads it live.
pub(crate) fn item(shared: Shared<'_>, repo: &str, number: u64, fresh: bool) -> Item {
    let body = json!({
        "op": "items", "repo": repo, "numbers": [number], "need": "state", "fresh": fresh,
    });
    let Some(reply) = (shared.post)("/gh/read", &body.to_string())
        .filter(|(status, _)| *status == 200)
        .and_then(|(_, text)| serde_json::from_str::<Value>(&text).ok())
    else {
        return Item::Unserved;
    };
    let Some(found) = reply
        .get("items")
        .and_then(|items| items.get(number.to_string()))
    else {
        return if reply.get("error").is_some() {
            Item::Unread
        } else {
            Item::Unserved
        };
    };
    let held = found.get("item");
    let text = |key: &str| {
        held.and_then(|item| item.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };

    match (text("title"), text("state"), text("url"), text("kind")) {
        (Some(title), Some(state), Some(url), Some(kind)) => Item::Found(Box::new(Issue {
            title,
            state,
            url,
            stale: found
                .get("ageMs")
                .and_then(Value::as_u64)
                .is_some_and(|age| age >= STALE_MS),
            pull: kind == "pr",
            labels: names(held.and_then(|item| item.get("labels"))),
            assignee: names(held.and_then(|item| item.get("assignees")))
                .into_iter()
                .next(),
            parent: held.and_then(|item| {
                let parent = item.get("parent")?;

                Some((
                    parent.get("repo")?.as_str()?.to_owned(),
                    parent.get("number")?.as_u64()?,
                ))
            }),
        })),
        _ => Item::Unread,
    }
}
