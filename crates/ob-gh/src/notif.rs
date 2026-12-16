//! The notification probe (port of `src/notif-probe.ts` and `src/notif-state.ts`): a free read of whether anything moved on the PRs
//! you follow. `GET /notifications` with `If-None-Match` and `If-Modified-Since`; a 304 costs no GraphQL points (it is REST
//! budget). Pure over an injected reader; the refresh keeps its old full read as the fallback for every outcome that is not a
//! clear answer. The state is the `<meta>/notif-probe.json` the TypeScript server reads and writes too.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::client::{GhClient, GhError, RestReply};

/// Notifications asked for per call; a full page may hide more, so it counts as a change.
pub const NOTIFS_PER_PAGE: usize = 50;

/// Longest a server's `X-Poll-Interval` is believed, so a bad header cannot silence the probe for long.
pub const MAX_POLL_SECONDS: u64 = 300;

/// Poll interval used when the reply names none.
pub const DEFAULT_POLL_SECONDS: u64 = 60;

/// What the probe remembers between calls.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotifState {
    /// The feed's `ETag`.
    pub etag: Option<String>,
    /// The feed's `Last-Modified`.
    pub last_modified: Option<String>,
    /// Not before this (ms since epoch): GitHub's `X-Poll-Interval`.
    pub next_at: u64,
    /// After a failed call, no call before this: the old probe runs meanwhile, so a token without the scope costs no call per refresh.
    pub retry_at: u64,
    /// When a real (GraphQL) probe last ran: a quiet notification feed cannot hide a silent CI change for ever.
    pub real_at: u64,
    /// `slug#number` to the `updated_at` of its newest notification already acted on.
    pub seen: BTreeMap<String, String>,
}

/// A clear answer from the feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifAnswer {
    /// Nothing watched moved.
    Unchanged(NotifState),
    /// A watched PR has a new notification (or the page was full: `prs` is then what it named, maybe none).
    Changed {
        /// The state to keep.
        state: NotifState,
        /// `slug#number` of each PR named, in the order first seen.
        prs: Vec<String>,
    },
}

impl NotifAnswer {
    /// The state to keep.
    #[must_use]
    pub const fn state(&self) -> &NotifState {
        match self {
            Self::Unchanged(signature)
            | Self::Changed {
                state: signature, ..
            } => signature,
        }
    }
}

/// What judging one reply gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifVerdict {
    /// A clear answer.
    Answer(NotifAnswer),
    /// No answer: the caller reads in full.
    Unusable(String),
}

/// The path and extra headers of one conditional read.
#[must_use]
pub fn notif_request(state: &NotifState) -> (String, Vec<(&'static str, String)>) {
    let mut headers = Vec::new();
    if let Some(etag) = state.etag.as_ref().filter(|err| !err.is_empty()) {
        headers.push(("if-none-match", etag.clone()));
    }
    if let Some(at) = state.last_modified.as_ref().filter(|err| !err.is_empty()) {
        headers.push(("if-modified-since", at.clone()));
    }
    (
        format!("/notifications?per_page={NOTIFS_PER_PAGE}"),
        headers,
    )
}

fn poll_ms(reply: &RestReply) -> u64 {
    let secs = reply
        .header("x-poll-interval")
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|number| *number > 0)
        .unwrap_or(DEFAULT_POLL_SECONDS);
    secs.min(MAX_POLL_SECONDS) * 1000
}

/// `slug#number` of a notification's subject, lower-cased.
fn pr_key(repo: &str, subject_url: &str) -> Option<String> {
    let (_, number) = subject_url.rsplit_once("/pulls/")?;
    (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| format!("{}#{number}", repo.to_lowercase()))
}

static PR_URL: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"github\.com/([^/]+/[^/]+)/pull/([0-9]+)").ok());

/// The `slug#number` of each PR url (`https://github.com/o/r/pull/1`), lower-cased.
#[must_use]
pub fn watched_keys<'a>(urls: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    let Some(re) = PR_URL.as_ref() else {
        return BTreeSet::new();
    };
    urls.into_iter()
        .filter_map(|url| {
            let check = re.captures(url)?;
            Some(format!(
                "{}#{}",
                check.get(1)?.as_str().to_lowercase(),
                check.get(2)?.as_str()
            ))
        })
        .collect()
}

/// Judge one reply. A 304 is unchanged. A 200 is changed only when a watched PR has a notification newer than the one already
/// acted on (reading a notification in the browser moves the feed's validators but not these), or the page is full. Anything
/// else is unusable and the caller reads in full.
#[must_use]
pub fn judge_notifs(
    reply: &RestReply,
    state: &NotifState,
    watched: &BTreeSet<String>,
    now: u64,
) -> NotifVerdict {
    // `seen` keeps only PRs still watched, so it cannot grow for ever
    let mut next = NotifState {
        next_at: now + poll_ms(reply),
        seen: state
            .seen
            .iter()
            .filter(|(key, _)| watched.contains(*key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        ..state.clone()
    };
    if reply.status == 304 {
        return NotifVerdict::Answer(NotifAnswer::Unchanged(next));
    }
    if reply.status != 200 {
        return NotifVerdict::Unusable(format!("HTTP {}", reply.status));
    }
    let Ok(body) = serde_json::from_str::<Value>(&reply.body) else {
        return NotifVerdict::Unusable("notifications reply was not JSON".into());
    };
    let Some(list) = body.as_array() else {
        return NotifVerdict::Unusable("notifications reply was not a list".into());
    };
    next.etag = reply.header("etag").map(str::to_owned);
    next.last_modified = reply.header("last-modified").map(str::to_owned);
    let mut prs: Vec<String> = Vec::new();
    for node in list.iter().filter(|node| node.is_object()) {
        let url = node
            .pointer("/subject/url")
            .and_then(Value::as_str)
            .unwrap_or("");
        let repo = node
            .pointer("/repository/full_name")
            .and_then(Value::as_str);
        let key = node
            .get("subject")
            .filter(|text| text.is_object())
            .zip(repo)
            .and_then(|(_, repo)| pr_key(repo, url));
        let at = node.get("updated_at").and_then(Value::as_str).unwrap_or("");
        let Some(key) = key else { continue };
        if !watched.contains(&key) || at <= state.seen.get(&key).map_or("", String::as_str) {
            continue;
        }
        if !prs.contains(&key) {
            prs.push(key.clone());
        }
        if at > next.seen.get(&key).map_or("", String::as_str) {
            next.seen.insert(key, at.to_owned());
        }
    }
    let full = list.len() >= NOTIFS_PER_PAGE;
    NotifVerdict::Answer(if prs.is_empty() && !full {
        NotifAnswer::Unchanged(next)
    } else {
        NotifAnswer::Changed { state: next, prs }
    })
}

/// Where `GET /notifications` is read from, injected.
pub trait NotifSource: Send + Sync {
    /// One REST read of `path` with extra headers.
    fn get(
        &self,
        path: &str,
        headers: &[(&str, &str)],
    ) -> impl Future<Output = Result<RestReply, GhError>> + Send;
}

impl NotifSource for GhClient {
    async fn get(&self, path: &str, headers: &[(&str, &str)]) -> Result<RestReply, GhError> {
        self.rest_get(path, headers, false).await
    }
}

/// One conditional read: skipped while `X-Poll-Interval` has not elapsed. Never fails: a failed call is `Unusable`.
pub async fn probe_notifs<Source: NotifSource>(
    source: &Source,
    state: &NotifState,
    watched: &BTreeSet<String>,
    now: u64,
) -> NotifVerdict {
    if now < state.next_at {
        return NotifVerdict::Answer(NotifAnswer::Unchanged(state.clone()));
    }
    let (path, headers) = notif_request(state);
    let headers: Vec<(&str, &str)> = headers
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    match source.get(&path, &headers).await {
        Ok(reply) => judge_notifs(&reply, state, watched, now),
        Err(err) => NotifVerdict::Unusable(err.to_string()),
    }
}

/// May the cached rows stand: the feed is quiet, and a real probe ran within `reconcile_ms`.
#[must_use]
pub fn is_quiet(answer: &NotifAnswer, state: &NotifState, now: u64, reconcile_ms: u64) -> bool {
    matches!(answer, NotifAnswer::Unchanged(_)) && now.saturating_sub(state.real_at) < reconcile_ms
}

/// `<meta>/notif-probe.json`.
#[must_use]
pub fn notif_state_path(meta: &Path) -> PathBuf {
    meta.join("notif-probe.json")
}

fn text_of(owner: &Map<String, Value>, key: &str) -> Option<String> {
    owner.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// The stored state; a file that cannot be read starts over.
#[must_use]
pub fn read_notif_state(meta: &Path) -> NotifState {
    let Ok(text) = std::fs::read_to_string(notif_state_path(meta)) else {
        return NotifState::default();
    };
    let Ok(Value::Object(raw)) = serde_json::from_str::<Value>(&text) else {
        return NotifState::default();
    };
    let number = |key: &str| raw.get(key).and_then(Value::as_u64).unwrap_or(0);
    NotifState {
        etag: text_of(&raw, "etag"),
        last_modified: text_of(&raw, "lastModified"),
        next_at: number("nextAt"),
        retry_at: number("retryAt"),
        real_at: number("realAt"),
        seen: raw
            .get("seen")
            .and_then(Value::as_object)
            .map_or_default(|owner| {
                owner
                    .iter()
                    .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                    .collect()
            }),
    }
}

/// Store `state`; only the owner reads it.
///
/// # Errors
/// The text of the I/O failure.
pub fn write_notif_state(meta: &Path, state: &NotifState) -> Result<(), String> {
    let mut object = Map::new();
    if let Some(err) = &state.etag {
        object.insert("etag".into(), Value::String(err.clone()));
    }
    if let Some(last_modified) = &state.last_modified {
        object.insert("lastModified".into(), Value::String(last_modified.clone()));
    }
    object.insert("nextAt".into(), state.next_at.into());
    object.insert("retryAt".into(), state.retry_at.into());
    object.insert("realAt".into(), state.real_at.into());
    object.insert(
        "seen".into(),
        Value::Object(
            state
                .seen
                .iter()
                .map(|(key, value)| (key.clone(), Value::String(value.clone())))
                .collect(),
        ),
    );
    let text = serde_json::to_string(&Value::Object(object)).map_err(|err| err.to_string())?;
    crate::files::write_atomic(&notif_state_path(meta), &format!("{text}\n"), 0o600)
}
