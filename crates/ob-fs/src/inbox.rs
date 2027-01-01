//! The workspace inbox, `<meta>/inbox/<ws>.json`, under the `mkdir` lock its writers take.

use std::collections::BTreeSet;
use std::fs::{self, DirBuilder};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{LockError, Pace, set_stale_aside, write_atomic_mode};

const LOCK_WAIT: Duration = Duration::from_secs(2);
const LOCK_STALE: Duration = Duration::from_secs(10);
const LOCK_POLL: Duration = Duration::from_millis(10);

/// The newest read events a file keeps.
const READ_KEPT: usize = 50;
/// The newest removed ids a file remembers, so none of them is added again.
const TRIMMED_KEPT: usize = 1000;

#[must_use]
pub fn path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("inbox").join(format!("{ws}.json"))
}

/// Priority: lower acts first.
const CHECK_RESULT: (&str, u8) = ("check-result", 3);
const CATEGORIES: [(&str, u8, Option<WakeClass>); 11] = [
    ("login", 1, Some(WakeClass::Task)),
    ("interrupted", 1, Some(WakeClass::Task)),
    ("conflict", 0, Some(WakeClass::Task)),
    ("ci-failure", 1, Some(WakeClass::Task)),
    ("message", 1, None),
    ("review-feedback", 2, Some(WakeClass::Task)),
    ("wait", 2, Some(WakeClass::Task)),
    (CHECK_RESULT.0, CHECK_RESULT.1, Some(WakeClass::Check)),
    ("agent-done", 4, None),
    ("next-stack", 5, Some(WakeClass::Task)),
    ("info", 6, None),
];

/// None for a category this build does not know.
#[must_use]
pub fn priority_of(category: &str) -> Option<u8> {
    CATEGORIES
        .iter()
        .find_map(|(name, priority, _)| (*name == category).then_some(*priority))
}

/// How an event reached the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    ToolCall,
    TurnEnd,
    Prompt,
    Wait,
    Wake,
}

impl Route {
    /// The spelling the inbox file keeps.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::ToolCall => "tool-call",
            Self::TurnEnd => "turn-end",
            Self::Prompt => "prompt",
            Self::Wait => "wait",
            Self::Wake => "wake",
        }
    }
}

/// Field order is the key order the inbox file keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::partial_pub_fields,
    reason = "category and priority come from CATEGORIES, so only constructors set them"
)]
pub struct Event {
    pub id: String,
    category: String,
    priority: u8,
    pub at_ms: u64,
    pub summary: String,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_at_ms: Option<u64>,
    /// The agent must acknowledge it. An event an earlier release added does not.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needs_ack: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acked_at_ms: Option<u64>,
    /// What it is about, such as `ci:o/r#1@<head>`: a newer event or a cause that is gone supersedes it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempts: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gave_up_at_ms: Option<u64>,
    /// Who added it, as its writer spells it; text, so a newer writer's value survives.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sender: Option<String>,
    /// A [`Route`] key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    /// Why the sender sent it, for the person reading the inbox.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Fields another writer added.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Event {
    #[must_use]
    pub fn category(&self) -> &str {
        &self.category
    }

    /// Lower acts first.
    #[must_use]
    pub const fn priority(&self) -> u8 {
        self.priority
    }

    /// None for a category this build does not know.
    #[must_use]
    pub fn new(
        id: String,
        category: &str,
        at_ms: u64,
        summary: String,
        body: String,
    ) -> Option<Self> {
        Some(Self {
            id,
            category: category.to_owned(),
            priority: priority_of(category)?,
            at_ms,
            summary,
            body,
            report_path: None,
            read_at_ms: None,
            needs_ack: needs_ack(category),
            acked_at_ms: None,
            groups: Vec::new(),
            superseded_at_ms: None,
            attempts: None,
            retry_at_ms: None,
            gave_up_at_ms: None,
            sender: None,
            route: None,
            why: None,
            extra: Map::new(),
        })
    }

    #[must_use]
    pub fn from_sender(self, sender: &str) -> Self {
        Self {
            sender: Some(sender.to_owned()),
            ..self
        }
    }

    /// Still waiting for the agent to acknowledge it.
    #[must_use]
    pub const fn awaits_ack(&self) -> bool {
        self.needs_ack && self.acked_at_ms.is_none() && self.superseded_at_ms.is_none()
    }

    /// The event once only `kept` of its groups still say something new: superseded when none do.
    fn keeping(self, kept: Vec<String>, now_ms: u64) -> Self {
        match (self.superseded_at_ms, kept.len()) {
            (None, 0) if !self.groups.is_empty() => self.superseded(now_ms),
            (None, left) if left < self.groups.len() => Self {
                groups: kept,
                ..self
            },
            _ => self,
        }
    }

    /// Replaced by a newer one, or about something that is gone: not delivered and not waiting for the agent.
    fn superseded(self, now_ms: u64) -> Self {
        Self {
            read_at_ms: self.read_at_ms.or(Some(now_ms)),
            superseded_at_ms: self.superseded_at_ms.or(Some(now_ms)),
            ..self
        }
    }

    /// Marked read at `now_ms`, having arrived by `route`.
    #[must_use]
    pub fn read_by(self, route: Route, now_ms: u64) -> Self {
        Self {
            read_at_ms: Some(now_ms),
            route: Some(route.key().to_owned()),
            ..self
        }
    }

    #[must_use]
    pub fn check_result(
        id: String,
        at_ms: u64,
        summary: String,
        body: String,
        report_path: Option<String>,
    ) -> Self {
        Self {
            id,
            category: CHECK_RESULT.0.to_owned(),
            priority: CHECK_RESULT.1,
            at_ms,
            summary,
            body,
            report_path,
            read_at_ms: None,
            needs_ack: false,
            acked_at_ms: None,
            groups: Vec::new(),
            superseded_at_ms: None,
            attempts: None,
            retry_at_ms: None,
            gave_up_at_ms: None,
            sender: None,
            route: None,
            why: None,
            extra: Map::new(),
        }
    }
}

/// Results of the agent's own work need no acknowledgement; everything else does.
fn needs_ack(category: &str) -> bool {
    !matches!(category, "check-result" | "agent-done")
}

/// Acknowledges the delivered events named, or every delivered one, and answers their ids. An event not yet delivered is
/// left, so nothing is acknowledged unseen. None when it could not be written.
#[must_use]
pub fn acknowledge(
    meta: &Path,
    ws: &str,
    ids: Option<&[String]>,
    pace: &impl Pace,
) -> Option<Vec<String>> {
    let now_ms = epoch_ms(pace);
    let mut done = Vec::new();
    let written = update(meta, ws, pace, |all| {
        all.into_iter()
            .map(|event| {
                let named = ids.is_none_or(|ids| ids.contains(&event.id));

                if !(named && event.awaits_ack() && event.read_at_ms.is_some()) {
                    return event;
                }
                done.push(event.id.clone());

                Event {
                    acked_at_ms: Some(now_ms),
                    ..event
                }
            })
            .collect()
    });

    written.then_some(done)
}

/// A group without the head commit it was raised on, and that commit.
fn split_head(group: &str) -> (&str, Option<&str>) {
    group
        .split_once('@')
        .map_or((group, None), |(subject, head)| (subject, Some(head)))
}

/// Whether a message about `new` says again what `old` said. Review feedback only adds up, and CI failures of one head
/// commit do too.
fn replaced(old: &str, new: &[String]) -> bool {
    let (subject, head) = split_head(old);

    !subject.starts_with("review:")
        && new
            .iter()
            .map(|group| split_head(group))
            .any(|(other, moved)| {
                other == subject
                    && (!subject.starts_with("ci:")
                        || head
                            .zip(moved)
                            .is_some_and(|(before, after)| before != after))
            })
}

/// Records what event `id` is about and supersedes the older events it replaces; an empty `id` only supersedes. False when it
/// could not be written.
#[must_use]
pub fn regroup(meta: &Path, ws: &str, id: &str, groups: &[String], pace: &impl Pace) -> bool {
    let now_ms = epoch_ms(pace);

    update(meta, ws, pace, |all| {
        // a quiet message wakes nobody, so it must not replace an unread one that still has to
        let quiet = all
            .iter()
            .any(|event| event.id == id && wake_class(&event.category).is_none());

        all.into_iter()
            .map(|event| {
                if event.id == id {
                    Event {
                        groups: groups.to_vec(),
                        ..event
                    }
                } else if quiet
                    && event.read_at_ms.is_none()
                    && wake_class(&event.category).is_some()
                {
                    event
                } else {
                    let kept = event
                        .groups
                        .iter()
                        .filter(|old| !replaced(old, groups))
                        .cloned()
                        .collect();
                    event.keeping(kept, now_ms)
                }
            })
            .collect()
    })
}

/// Drops the causes in `gone`, named without a head commit, and supersedes the events left with none. False when it could not
/// be written.
#[must_use]
pub fn clear_groups(meta: &Path, ws: &str, gone: &[String], pace: &impl Pace) -> bool {
    let is_gone = |group: &String| gone.iter().any(|one| one == split_head(group).0);

    // nothing to clear: take no lock
    if !read(meta, ws)
        .iter()
        .any(|event| event.superseded_at_ms.is_none() && event.groups.iter().any(is_gone))
    {
        return true;
    }
    let now_ms = epoch_ms(pace);

    update(meta, ws, pace, |all| {
        all.into_iter()
            .map(|event| {
                let kept = event
                    .groups
                    .iter()
                    .filter(|group| !is_gone(group))
                    .cloned()
                    .collect();
                event.keeping(kept, now_ms)
            })
            .collect()
    })
}

/// None for an unknown category or a missing or mistyped required field. A number that is not a whole non-negative one reads as absent.
fn parse_event(value: &Value) -> Option<Event> {
    let mut extra = value.as_object()?.clone();
    let mut take = |key: &str| extra.shift_remove(key);
    let text = |found: Option<Value>| found.and_then(|value| value.as_str().map(str::to_owned));
    let number = |found: Option<Value>| found.and_then(|value| value.as_u64());
    let category = text(take("category"))?;
    let priority = priority_of(&category)?;
    let _stored = take("priority");

    Some(Event {
        id: text(take("id"))?,
        category,
        priority,
        at_ms: number(take("atMs"))?,
        summary: text(take("summary"))?,
        body: text(take("body")).unwrap_or_default(),
        report_path: text(take("reportPath")),
        read_at_ms: number(take("readAtMs")),
        needs_ack: take("needsAck").and_then(|value| value.as_bool()) == Some(true),
        acked_at_ms: number(take("ackedAtMs")),
        groups: take("groups")
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default(),
        superseded_at_ms: number(take("supersededAtMs")),
        attempts: number(take("attempts")),
        retry_at_ms: number(take("retryAtMs")),
        gave_up_at_ms: number(take("gaveUpAtMs")),
        sender: text(take("sender")),
        route: text(take("route")),
        why: text(take("why")),
        extra,
    })
}

#[must_use]
pub fn read(meta: &Path, ws: &str) -> Vec<Event> {
    events(&path(meta, ws))
        .iter()
        .filter_map(parse_event)
        .collect()
}

/// Unknown events are kept, a trimmed id is not added again, and a file that holds nothing is removed. False when the lock was not got or the file not written.
#[must_use]
pub fn update(
    meta: &Path,
    ws: &str,
    pace: &impl Pace,
    change: impl FnOnce(Vec<Event>) -> Vec<Event>,
) -> bool {
    let file = path(meta, ws);
    let Some(_lock) = lock(&file, pace) else {
        return false;
    };
    let mut known = Vec::new();
    let mut unknown = Vec::new();

    for value in events(&file) {
        match parse_event(&value) {
            Some(event) => known.push(event),
            None => unknown.push(value),
        }
    }
    let next: Result<Vec<Value>, _> = change(known).iter().map(serde_json::to_value).collect();
    let Ok(mut next) = next else {
        return false;
    };
    next.append(&mut unknown);
    let trimmed = Trimmed::load(&file);
    next.retain(|event| !trimmed.holds(text_of(event, "id")));

    if next.is_empty() && trimmed.count == 0 {
        fs::remove_file(&file).is_ok() || !file.exists()
    } else {
        save(&file, &next)
    }
}

fn is_unread(event: &Value) -> bool {
    event.get("readAtMs").and_then(Value::as_u64).is_none()
}

fn root(file: &Path) -> Option<Value> {
    fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
}

/// The read events removed from a file: how many, and the newest ids.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Trimmed {
    count: u64,
    ids: Vec<String>,
}

impl Trimmed {
    fn load(file: &Path) -> Self {
        root(file).map_or_default(|mut root| Self::of(&mut root))
    }

    /// Takes the record out of a file's root.
    fn of(root: &mut Value) -> Self {
        root.get_mut("trimmed")
            .and_then(|held| serde_json::from_value(held.take()).ok())
            .unwrap_or_default()
    }

    fn holds(&self, id: &str) -> bool {
        self.ids.iter().any(|held| held == id)
    }

    fn with(self, removed: Vec<String>) -> Self {
        let count = self
            .count
            .saturating_add(u64::try_from(removed.len()).unwrap_or(u64::MAX));
        let mut ids = self.ids;
        ids.extend(removed);
        let ids = ids.split_off(ids.len().saturating_sub(TRIMMED_KEPT));

        Self { count, ids }
    }
}

/// [`read`] and how many read events were removed, from one version of the file.
#[must_use]
pub fn read_with_trimmed(meta: &Path, ws: &str) -> (Vec<Event>, u64) {
    let mut root = root(&path(meta, ws)).unwrap_or_default();
    let count = Trimmed::of(&mut root).count;
    let events = events_of(&mut root)
        .iter()
        .filter_map(parse_event)
        .collect();

    (events, count)
}

/// The events to keep and the ids of the oldest read ones past [`READ_KEPT`], oldest first. Unknown events stay.
fn trim(events: &[Value]) -> (Vec<&Value>, Vec<String>) {
    let mut read: Vec<(u64, usize)> = events
        .iter()
        .enumerate()
        .filter_map(|(at, event)| {
            let event = parse_event(event).filter(|event| !event.awaits_ack())?;

            Some((event.read_at_ms?, at))
        })
        .collect();
    read.sort_unstable();
    let excess = read.len().saturating_sub(READ_KEPT);
    let removed: Vec<usize> = read.into_iter().take(excess).map(|(_, at)| at).collect();
    let gone: BTreeSet<usize> = removed.iter().copied().collect();
    let kept = events
        .iter()
        .enumerate()
        .filter(|(at, _)| !gone.contains(at))
        .map(|(_, event)| event)
        .collect();
    let ids = removed
        .iter()
        .filter_map(|at| events.get(*at))
        .map(|event| text_of(event, "id").to_owned())
        .collect();

    (kept, ids)
}

fn events_of(root: &mut Value) -> Vec<Value> {
    root.get_mut("events")
        .and_then(|events| events.as_array_mut())
        .map_or_default(std::mem::take)
}

fn events(file: &Path) -> Vec<Value> {
    root(file).map_or_default(|mut root| events_of(&mut root))
}

fn text_of<'event>(event: &'event Value, key: &str) -> &'event str {
    event.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn render(event: &Value) -> String {
    let mut out = format!(
        "[{}] {}",
        text_of(event, "category"),
        text_of(event, "summary")
    );
    if event.get("needsAck").and_then(Value::as_bool) == Some(true) {
        out.push_str("\nacknowledge: overbridge inbox ack ");
        out.push_str(text_of(event, "id"));
    }
    let body = text_of(event, "body").trim_end();
    let report = text_of(event, "reportPath");

    // Before the body, so a cut never loses where the rest is.
    if !report.is_empty() {
        out.push_str("\nfull output: ");
        out.push_str(report);
    }
    if !body.trim().is_empty() {
        out.push('\n');
        out.push_str(body);
    }

    out
}

fn cut(text: String, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text;
    }
    let kept: String = text.chars().take(limit).collect();

    format!("{kept}\n(cut)")
}

/// Takes the most urgent, then oldest, events that fit in `limit` characters; at least one is taken, cut to the limit. Taken ones are marked read.
fn take(
    events: &mut [Value],
    limit: usize,
    (now_ms, turn): (u64, Option<u64>),
    vouch: Vouch<'_>,
    route: &dyn Fn(u64) -> Route,
) -> Vec<String> {
    let mut order: Vec<&mut Value> = events.iter_mut().filter(|event| is_unread(event)).collect();

    order.sort_by_key(|event| {
        let number = |key: &str| event.get(key).and_then(Value::as_u64).unwrap_or(u64::MAX);

        (number("priority"), number("atMs"))
    });
    let mut taken = Vec::new();
    let mut used = 0_usize;
    let mut vouched = false;

    for event in order {
        // no event's own text may pass for the notice
        let (marker, quoted) = vouch.marker;
        let text = cut(render(event).replace(marker, quoted), limit);
        // The blank line that joins it to the one before.
        used = used.saturating_add(text.chars().count().saturating_add(if taken.is_empty() {
            0
        } else {
            2
        }));

        if !taken.is_empty() && used > limit {
            break;
        }
        let signed = (vouch.holds)(event);
        let by = route(
            event
                .get("atMs")
                .and_then(Value::as_u64)
                .unwrap_or_default(),
        );

        if let Some(fields) = event.as_object_mut() {
            fields.insert("readAtMs".to_owned(), json!(now_ms));
            fields.insert("route".to_owned(), json!(by.key()));
            if let Some(at) = turn {
                fields.insert("turnAt".to_owned(), json!(at));
            }
            taken.push(text);
            vouched |= signed;
        }
    }

    if vouched {
        taken.insert(0, vouch.notice.to_owned());
    }

    taken
}

#[must_use]
pub fn has_unread(meta: &Path, ws: &str) -> bool {
    events(&path(meta, ws)).iter().any(is_unread)
}

/// How many events of `ws` nobody has read.
#[must_use]
pub fn unread_count(meta: &Path, ws: &str) -> u64 {
    let unread = events(&path(meta, ws))
        .iter()
        .filter(|event| is_unread(event))
        .count();

    u64::try_from(unread).unwrap_or(u64::MAX)
}

/// How many unread events of `ws` delivery gave up on.
#[must_use]
pub fn stuck_count(meta: &Path, ws: &str) -> u64 {
    let stuck = events(&path(meta, ws))
        .iter()
        .filter(|event| is_unread(event))
        .filter(|event| event.get("gaveUpAtMs").and_then(Value::as_u64).is_some())
        .count();

    u64::try_from(stuck).unwrap_or(u64::MAX)
}

/// How long an unread event can still reopen a session.
const WAKE_MAX_AGE_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeClass {
    Check,
    /// A conflict, CI, review feedback or a landed blocker.
    Task,
}

/// None for a category that wakes nothing.
#[must_use]
pub fn wake_class(category: &str) -> Option<WakeClass> {
    CATEGORIES
        .iter()
        .find(|(name, ..)| *name == category)
        .and_then(|(.., class)| *class)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waiting {
    pub class: WakeClass,
    /// It says a wait or a block ended.
    pub unblock: bool,
    /// Its sender asked for a new conversation.
    pub fresh: bool,
    /// When it was sent, or when a person last retried it.
    pub at_ms: u64,
}

impl Waiting {
    /// An old inbox never brings back a fleet.
    #[must_use]
    pub const fn is_recent(&self, now_ms: u64) -> bool {
        self.at_ms.saturating_add(WAKE_MAX_AGE_MS) > now_ms
    }
}

#[must_use]
pub fn waking(meta: &Path, ws: &str) -> Vec<Waiting> {
    events(&path(meta, ws))
        .iter()
        .filter(|event| is_unread(event) && event.get("gaveUpAtMs").is_none())
        .filter_map(|event| {
            let sent = event.get("atMs").and_then(Value::as_u64)?;
            let retried = event.get("retriedAtMs").and_then(Value::as_u64);
            let at_ms = retried.map_or(sent, |again| again.max(sent));
            let class = wake_class(text_of(event, "category"))?;

            let id = text_of(event, "id");
            let unblock = ["wait:", "blocker:"]
                .iter()
                .any(|kind| id.starts_with(kind));

            Some(Waiting {
                class,
                unblock,
                fresh: event.get("fresh").and_then(Value::as_bool) == Some(true),
                at_ms,
            })
        })
        .collect()
}

/// What `take_unread` would give, left unread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peeked {
    pub text: String,
    pub ids: Vec<String>,
}

/// None when there are none.
#[must_use]
pub fn peek_unread(meta: &Path, ws: &str, limit: usize, vouch: Vouch<'_>) -> Option<Peeked> {
    // No event is read at this time, so it marks what was just taken.
    const TAKEN: u64 = u64::MAX;
    let mut held = events(&path(meta, ws));
    // nothing here is saved, so the route is never seen
    let text = take(&mut held, limit, (TAKEN, None), vouch, &|_| Route::Wait).join("\n\n");
    let ids = held
        .iter()
        .filter(|event| event.get("readAtMs").and_then(Value::as_u64) == Some(TAKEN))
        .map(|event| text_of(event, "id").to_owned())
        .collect();

    (!text.is_empty()).then_some(Peeked { text, ids })
}

/// For a waiting call. Marks no other event. False when the inbox could not be written.
#[must_use]
pub fn mark_read(meta: &Path, ws: &str, ids: &[String], pace: &impl Pace, now_ms: u64) -> bool {
    let file = path(meta, ws);
    let Some(_lock) = lock(&file, pace) else {
        return false;
    };
    let mut held = events(&file);
    let turn = open_turn(meta, ws);

    for event in &mut held {
        let delivered = ids.iter().any(|id| id == text_of(event, "id"));

        if let Some(fields) = event.as_object_mut().filter(|_| delivered) {
            fields.insert("readAtMs".to_owned(), json!(now_ms));
            fields.insert("route".to_owned(), json!(Route::Wait.key()));
            if let Some(at) = turn {
                fields.insert("turnAt".to_owned(), json!(at));
            }
        }
    }

    save(&file, &held)
}

/// The newest turn of `<meta>/turn/<ws>.ring.json` (`ob-turn` writes it): its start, whether it is open, and when the one before it ended.
fn newest_turn(meta: &Path, ws: &str) -> Option<(u64, bool, u64)> {
    let ring = root(&meta.join("turn").join(format!("{ws}.ring.json")))?;
    let mut turns = ring.as_array()?.iter().rev();
    let last = turns.next()?;
    let before = turns
        .next()
        // an interrupted turn has no end time, so its start bounds what came after it
        .and_then(|turn| turn.get("endedAt").or_else(|| turn.get("at"))?.as_u64())
        .unwrap_or_default();

    Some((last.get("at")?.as_u64()?, last.get("end").is_none(), before))
}

/// The start of the turn still running, which is the one that handles what is delivered now.
#[must_use]
pub fn open_turn(meta: &Path, ws: &str) -> Option<u64> {
    newest_turn(meta, ws).and_then(|(at, open, _)| open.then_some(at))
}

/// Gives the running turn what a session start delivered before its prompt: read on a wake, since the last turn ended, in no turn yet.
pub fn claim_turn(meta: &Path, ws: &str, pace: &impl Pace) {
    let Some((at, true, since)) = newest_turn(meta, ws) else {
        return;
    };
    let unclaimed = |event: &Value| {
        event.get("turnAt").is_none()
            && text_of(event, "route") == Route::Wake.key()
            && event
                .get("readAtMs")
                .and_then(Value::as_u64)
                .is_some_and(|read| read >= since)
    };
    let file = path(meta, ws);

    // Nothing to claim: take no lock.
    if !events(&file).iter().any(unclaimed) {
        return;
    }
    let Some(_lock) = lock(&file, pace) else {
        return;
    };
    let mut held = events(&file);

    for event in &mut held {
        let mine = unclaimed(event);

        if let Some(fields) = event.as_object_mut().filter(|_| mine) {
            fields.insert("turnAt".to_owned(), json!(at));
        }
    }
    save(&file, &held);
}

/// What a delivery says ahead of its events when one of them is vouched for. The caller decides which are.
#[derive(Clone, Copy)]
pub struct Vouch<'a> {
    /// Put before the events. No event text can come ahead of it.
    pub notice: &'a str,
    /// Text of `notice` that an event may not hold, and what replaces it there.
    pub marker: (&'a str, &'a str),
    pub holds: &'a dyn Fn(&Value) -> bool,
}

impl std::fmt::Debug for Vouch<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("Vouch")
            .field("notice", &self.notice)
            .finish_non_exhaustive()
    }
}

/// One take of the unread events.
#[derive(Clone, Copy)]
pub struct Delivery<'a> {
    /// The most characters the text may hold.
    pub limit: usize,
    pub now_ms: u64,
    /// How an event added at the given time arrived.
    pub route: &'a dyn Fn(u64) -> Route,
}

impl std::fmt::Debug for Delivery<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("Delivery")
            .field("limit", &self.limit)
            .field("now_ms", &self.now_ms)
            .finish_non_exhaustive()
    }
}

/// None when there are none or the lock stayed held.
///
/// # Errors
/// The lock folder cannot be made or the file cannot be written; nothing is taken then.
pub fn take_unread(
    meta: &Path,
    ws: &str,
    (delivery, vouch): (Delivery<'_>, Vouch<'_>),
    pace: &impl Pace,
) -> Result<Option<String>, LockError> {
    let Delivery {
        limit,
        now_ms,
        route,
    } = delivery;
    let file = path(meta, ws);

    // Nothing unread: take no lock.
    if !events(&file).iter().any(is_unread) {
        return Ok(None);
    }
    let Some(_lock) = lock(&file, pace) else {
        return Ok(None);
    };
    let mut held = events(&file);
    let turn = open_turn(meta, ws);
    let taken = take(&mut held, limit, (now_ms, turn), vouch, route);
    let written = save(&file, &held);

    Ok((written && !taken.is_empty()).then(|| taken.join("\n\n")))
}

struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        drop(fs::remove_dir(&self.0));
    }
}

fn lock(file: &Path, pace: &impl Pace) -> Option<Lock> {
    let lock = PathBuf::from(format!("{}.lock", file.display()));
    let started = pace.now();
    let deadline = started.checked_add(LOCK_WAIT).unwrap_or(started);

    fs::create_dir_all(file.parent()?).ok()?;
    while DirBuilder::new().create(&lock).is_err() {
        let stale = |held: &Path| {
            fs::metadata(held)
                .and_then(|found| found.modified())
                .ok()
                .and_then(|modified| SystemTime::now().duration_since(modified).ok())
                .is_some_and(|age| age > LOCK_STALE)
        };

        if let Ok(Some(aside)) = set_stale_aside(&lock, stale) {
            drop(fs::remove_dir(aside));
        }
        if pace.now() >= deadline {
            return None;
        }
        pace.pause(LOCK_POLL);
    }

    Some(Lock(lock))
}

fn save(file: &Path, events: &[Value]) -> bool {
    let (kept, removed) = trim(events);
    let trimmed = Trimmed::load(file).with(removed);
    let root = if trimmed.count == 0 {
        json!({ "events": kept })
    } else {
        json!({ "events": kept, "trimmed": trimmed })
    };
    let text = format!("{root}\n");

    write_atomic_mode(file, text.as_bytes(), 0o600).is_ok()
}

/// A producer may find it again on a later pass.
#[derive(Debug, Clone, Copy)]
pub struct Once<'a> {
    pub id: &'a str,
    pub category: &'a str,
    pub priority: u8,
    pub summary: &'a str,
    pub body: &'a str,
    pub sender: &'a str,
}

/// No-op if the id is already held; false when it could not be written.
#[must_use]
pub fn push_once(meta: &Path, ws: &str, once: &Once<'_>, pace: &impl Pace) -> bool {
    let file = path(meta, ws);
    let Some(_lock) = lock(&file, pace) else {
        return false;
    };
    let mut held = events(&file);

    if held.iter().any(|event| text_of(event, "id") == once.id)
        || Trimmed::load(&file).holds(once.id)
    {
        return true;
    }
    held.push(json!({
        "id": once.id, "category": once.category, "priority": once.priority, "atMs": epoch_ms(pace),
        "summary": once.summary, "body": once.body, "sender": once.sender,
        "needsAck": needs_ack(once.category),
    }));

    save(&file, &held)
}

fn epoch_ms(pace: &impl Pace) -> u64 {
    pace.now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or(0)
}

#[must_use]
pub fn holds_unread(meta: &Path, ws: &str, id: &str) -> bool {
    events(&path(meta, ws))
        .iter()
        .any(|event| text_of(event, "id") == id && is_unread(event))
}

#[must_use]
pub fn holds(meta: &Path, ws: &str, id: &str) -> bool {
    let file = path(meta, ws);

    events(&file).iter().any(|event| text_of(event, "id") == id) || Trimmed::load(&file).holds(id)
}

/// An event to add now, under an id made from its category and time.
#[derive(Debug, Clone, Copy)]
pub struct Draft<'a> {
    pub category: &'a str,
    pub summary: &'a str,
    pub body: &'a str,
    pub sender: &'a str,
    /// Why the sender sent it, for the person reading the inbox.
    pub why: Option<&'a str>,
    /// Its workspace should start a new conversation when it is thawed for it.
    pub fresh: bool,
    /// Keep a whole copy of a long body that the workspace can read, for one a delivery may cut.
    pub keep_report: bool,
}

/// A writer's proof over a new event, stored beside it under the summary that names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seal {
    pub proof: String,
    pub summary: &'static str,
}

/// Why [`retry`] put nothing back in line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RetryError {
    #[error("the inbox is locked")]
    Locked,
    #[error("that message is not waiting for a retry")]
    NotStuck,
    #[error("the inbox could not be written")]
    Write,
}

/// Puts an event delivery gave up on back in line: unread, with no attempts counted.
///
/// # Errors
///
/// When the inbox cannot be written, or holds no unread event `id` that delivery gave up on.
pub fn retry(meta: &Path, ws: &str, id: &str, pace: &impl Pace) -> Result<(), RetryError> {
    let file = path(meta, ws);
    let _lock = lock(&file, pace).ok_or(RetryError::Locked)?;
    let mut held = events(&file);
    let event = held
        .iter_mut()
        .find(|event| text_of(event, "id") == id && is_unread(event))
        .and_then(Value::as_object_mut)
        .filter(|event| event.contains_key("gaveUpAtMs"))
        .ok_or(RetryError::NotStuck)?;

    for key in ["gaveUpAtMs", "attempts", "retryAtMs"] {
        event.shift_remove(key);
    }
    event.insert("retriedAtMs".to_owned(), epoch_ms(pace).into());
    save(&file, &held).then_some(()).ok_or(RetryError::Write)
}

/// The new id; none when it was not written. `seal` is given the id and time of the event.
#[must_use]
pub fn push(
    meta: &Path,
    ws: &str,
    (draft, seal): (&Draft<'_>, impl FnOnce(&str, u64) -> Option<Seal>),
    pace: &impl Pace,
) -> Option<String> {
    let file = path(meta, ws);
    let _lock = lock(&file, pace)?;
    let now_ms = epoch_ms(pace);
    let Draft {
        category,
        summary,
        body,
        ..
    } = *draft;
    let mut held = events(&file);
    let id = format!("{category}-{now_ms}-{}", held.len());

    let mut event = json!({
        "id": id, "category": category, "priority": priority_of(category), "atMs": now_ms,
        "summary": summary, "body": body, "sender": draft.sender,
        "needsAck": needs_ack(category),
    });
    if let Some((why, fields)) = draft.why.zip(event.as_object_mut()) {
        fields.insert("why".to_owned(), json!(why));
    }
    if draft.fresh
        && let Some(fields) = event.as_object_mut()
    {
        fields.insert("fresh".to_owned(), json!(true));
    }
    if draft.keep_report && body.chars().count() > REPORT_OVER {
        let report = meta.join("tmp").join(ws).join(format!("{id}.txt"));
        let kept = report
            .parent()
            .is_some_and(|folder| fs::create_dir_all(folder).is_ok())
            && fs::write(&report, body).is_ok();
        if !kept {
            return None;
        }
        if let Some(fields) = event.as_object_mut() {
            fields.insert("reportPath".to_owned(), json!(report));
        }
    }
    if let Some((seal, fields)) = seal(&id, now_ms).zip(event.as_object_mut()) {
        fields.insert("proof".to_owned(), json!(seal.proof));
        fields.insert("summary".to_owned(), json!(seal.summary));
    }
    held.push(event);

    save(&file, &held).then_some(id)
}

/// A longer message is also written to a file named in the event.
const REPORT_OVER: usize = 800;

/// Claimed by a workspace's idle waiter: a running pid says the session can be woken, an empty file that a restart was
/// asked for.
#[must_use]
pub fn waiter_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("inbox").join(format!("{ws}.waiter"))
}

/// A new session with no waiter after this long is taken to have none.
const WAITER_GRACE_MS: u64 = 60_000;

/// A pid counts while its process runs, or while the agent's record is fresh: at a turn's end the next waiter has not
/// written its pid yet. A file with no pid is a restart already asked for.
fn waiter_held(meta: &Path, ws: &str, now_ms: u64) -> bool {
    fs::read_to_string(waiter_path(meta, ws)).is_ok_and(|token| {
        token
            .parse()
            .ok()
            .is_none_or(|pid| crate::liveness::pid_alive(pid) || just_recorded(meta, ws, now_ms))
    })
}

fn just_recorded(meta: &Path, ws: &str, now_ms: u64) -> bool {
    fs::metadata(crate::liveness::agent_state_path(meta, ws))
        .and_then(|record| record.modified())
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .is_some_and(|at| {
            u128::from(now_ms) < at.as_millis().saturating_add(u128::from(WAITER_GRACE_MS))
        })
}

/// An event waits for a session no waiter will wake: its waiter was killed, or never started.
#[must_use]
pub fn stranded(meta: &Path, ws: &str, now_ms: u64) -> bool {
    if waiter_held(meta, ws, now_ms) {
        return false;
    }
    let inbox: Option<Value> = fs::read_to_string(path(meta, ws))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());

    inbox
        .as_ref()
        .and_then(|inbox| inbox.get("events")?.as_array())
        .is_some_and(|events| {
            events.iter().any(|event| {
                event.get("readAtMs").is_none()
                    && event.get("gaveUpAtMs").is_none()
                    && event
                        .get("atMs")
                        .and_then(Value::as_u64)
                        .is_some_and(|at| at.saturating_add(WAITER_GRACE_MS) <= now_ms)
            })
        })
}

/// Claims the waiter file with no waiter behind it, so a stranded session is restarted only once.
///
/// # Errors
/// The file cannot be written.
pub fn claim_waiter(meta: &Path, ws: &str) -> std::io::Result<()> {
    fs::write(waiter_path(meta, ws), "")
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::SystemPace;

    fn seed(meta: &Path, events: &Value) {
        fs::create_dir_all(meta.join("inbox")).unwrap();
        fs::write(path(meta, "w1"), json!({ "events": events }).to_string()).unwrap();
    }

    fn event(id: &str, priority: u64, summary: &str) -> Value {
        json!({"id": id, "category": "info", "priority": priority, "atMs": 1, "summary": summary, "body": ""})
    }

    const UNVOUCHED: Vouch<'_> = Vouch {
        notice: "NOTICE",
        marker: ("verified:", "verified (quoted):"),
        holds: &|_| false,
    };

    fn note(meta: &Path, ws: &str, category: &str, fresh: bool) -> Option<String> {
        let draft = Draft {
            category,
            summary: "s",
            body: "b",
            sender: "watch",
            why: None,
            fresh,
            keep_report: false,
        };
        push(meta, ws, (&draft, |_, _| None), &SystemPace)
    }

    /// What the next delivery to `ws` says.
    fn delivered(meta: &Path, ws: &str) -> String {
        take_unread(
            meta,
            ws,
            (
                Delivery {
                    limit: 1000,
                    now_ms: 9,
                    route: &|_| Route::ToolCall,
                },
                UNVOUCHED,
            ),
            &SystemPace,
        )
        .unwrap()
        .unwrap()
    }

    #[test]
    fn takes_unread_events_once_most_urgent_first() {
        let meta = tempfile::tempdir().unwrap();
        seed(
            meta.path(),
            &json!([event("a", 6, "later"), event("b", 0, "first")]),
        );

        let take = || {
            take_unread(
                meta.path(),
                "w1",
                (
                    Delivery {
                        limit: 1000,
                        now_ms: 9,
                        route: &|_| Route::ToolCall,
                    },
                    UNVOUCHED,
                ),
                &SystemPace,
            )
            .unwrap()
        };

        assert_eq!(take().as_deref(), Some("[info] first\n\n[info] later"));
        assert_eq!(take(), None);
    }

    #[test]
    fn a_cut_event_keeps_its_report_path() {
        let meta = tempfile::tempdir().unwrap();
        let mut long = event("a", 3, "failed");
        long["body"] = json!("x".repeat(100));
        long["reportPath"] = json!("/r/1.log");
        seed(meta.path(), &json!([long]));

        let got = take_unread(
            meta.path(),
            "w1",
            (
                Delivery {
                    limit: 40,
                    now_ms: 9,
                    route: &|_| Route::ToolCall,
                },
                UNVOUCHED,
            ),
            &SystemPace,
        )
        .unwrap()
        .unwrap();

        assert!(got.starts_with("[info] failed\nfull output: /r/1.log\n"));
    }

    #[test]
    fn an_unacknowledged_event_is_never_trimmed() {
        let meta = tempfile::tempdir().unwrap();
        let mut events: Vec<Value> = vec![json!({
            "id": "owed", "category": "conflict", "priority": 0, "atMs": 1, "summary": "s", "readAtMs": 1, "needsAck": true,
        })];
        events.extend((0..=READ_KEPT).map(|at| {
            json!({ "id": format!("r{at}"), "category": "info", "priority": 6, "atMs": 2, "summary": "s", "readAtMs": 2 + at })
        }));
        seed(meta.path(), &json!(events));

        assert!(update(meta.path(), "w1", &SystemPace, |all| all));

        let held = read(meta.path(), "w1");
        assert_eq!((held.len(), held[0].id.as_str()), (READ_KEPT + 1, "owed"));
    }

    #[rstest]
    #[case::conflict_replaces("conflict:o/r#1", "conflict:o/r#1", false)]
    #[case::other_pr_stays("conflict:o/r#1", "conflict:o/r#2", true)]
    #[case::ci_new_head_replaces("ci:o/r#1@a", "ci:o/r#1@b", false)]
    #[case::ci_same_head_adds("ci:o/r#1@a", "ci:o/r#1@a", true)]
    #[case::review_adds("review:o/r#1", "review:o/r#1", true)]
    fn a_newer_event_supersedes_what_it_says_again(
        #[case] old: &str,
        #[case] new: &str,
        #[case] owed: bool,
    ) {
        let meta = tempfile::tempdir().unwrap();
        for group in [old, new] {
            let id = note(meta.path(), "w1", "ci-failure", false).unwrap();
            assert!(regroup(
                meta.path(),
                "w1",
                &id,
                &[group.to_owned()],
                &SystemPace
            ));
        }

        assert_eq!(read(meta.path(), "w1")[0].awaits_ack(), owed);
    }

    #[test]
    fn a_quiet_nudge_leaves_an_unread_message_that_must_still_wake() {
        let meta = tempfile::tempdir().unwrap();
        for category in ["conflict", "info"] {
            let id = note(meta.path(), "w1", category, false).unwrap();
            let groups = ["conflict:o/r#1".to_owned()];
            assert!(regroup(meta.path(), "w1", &id, &groups, &SystemPace));
        }

        assert!(read(meta.path(), "w1")[0].awaits_ack());
    }

    #[test]
    fn causes_repeated_one_at_a_time_supersede_the_message_that_named_both() {
        let meta = tempfile::tempdir().unwrap();
        let id = note(meta.path(), "w1", "ci-failure", false).unwrap();
        let groups = ["conflict:o/r#1", "ci:o/r#1@a"].map(str::to_owned);
        assert!(regroup(meta.path(), "w1", &id, &groups, &SystemPace));
        let owed = |group: &str| {
            assert!(regroup(
                meta.path(),
                "w1",
                "",
                &[group.to_owned()],
                &SystemPace
            ));
            read(meta.path(), "w1")[0].awaits_ack()
        };

        assert_eq!([owed("conflict:o/r#1"), owed("ci:o/r#1@b")], [true, false]);
    }

    #[test]
    fn an_event_is_cleared_once_every_cause_is_gone() {
        let meta = tempfile::tempdir().unwrap();
        let id = note(meta.path(), "w1", "conflict", false).unwrap();
        let groups = ["conflict:o/r#1", "ci:o/r#1@a"].map(str::to_owned);
        assert!(regroup(meta.path(), "w1", &id, &groups, &SystemPace));
        let owed = |gone: &[&str]| {
            let gone: Vec<String> = gone.iter().map(|&one| one.to_owned()).collect();
            assert!(clear_groups(meta.path(), "w1", &gone, &SystemPace));
            read(meta.path(), "w1")[0].awaits_ack()
        };

        assert_eq!(
            [
                owed(&["conflict:o/r#1"]),
                owed(&["conflict:o/r#1", "ci:o/r#1"])
            ],
            [true, false]
        );
        assert_eq!(has_unread(meta.path(), "w1"), false);
    }

    #[rstest]
    #[case::running(std::process::id(), false)]
    #[case::killed(999_999_999, true)]
    fn a_waiter_holds_a_session_only_while_it_runs(#[case] pid: u32, #[case] want: bool) {
        let meta = tempfile::tempdir().unwrap();
        seed(meta.path(), &json!([event("a", 1, "one")]));
        fs::write(waiter_path(meta.path(), "w1"), pid.to_string()).unwrap();

        assert_eq!(stranded(meta.path(), "w1", 70_000), want);
    }

    #[test]
    fn a_dead_waiter_is_not_stranded_while_the_turn_has_just_ended() {
        let meta = tempfile::tempdir().unwrap();
        seed(meta.path(), &json!([event("a", 1, "one")]));
        fs::write(waiter_path(meta.path(), "w1"), "999999999").unwrap();
        let record = crate::liveness::agent_state_path(meta.path(), "w1");
        fs::create_dir_all(record.parent().unwrap()).unwrap();
        fs::write(record, "{}").unwrap();

        assert_eq!(stranded(meta.path(), "w1", 70_000), false);
    }

    #[test]
    fn only_an_old_unread_event_with_no_waiter_is_stranded() {
        let meta = tempfile::tempdir().unwrap();
        seed(meta.path(), &json!([event("a", 1, "one")]));

        let young = stranded(meta.path(), "w1", 1000);
        let old = stranded(meta.path(), "w1", 70_000);
        claim_waiter(meta.path(), "w1").unwrap();

        assert_eq!(
            [young, old, stranded(meta.path(), "w1", 70_000)],
            [false, true, false]
        );
    }

    #[test]
    fn only_unread_events_worth_a_wake_are_waking_and_they_age() {
        let meta = tempfile::tempdir().unwrap();
        let held = |category: &str, extra: &str| {
            let mut one =
                json!({"id": category, "category": category, "atMs": 100, "summary": "s"});
            if !extra.is_empty() {
                one[extra] = json!(1);
            }
            one
        };
        seed(
            meta.path(),
            &json!([
                held("check-result", ""),
                held("conflict", ""),
                held("info", ""),
                held("ci-failure", "readAtMs"),
                held("review-feedback", "gaveUpAtMs"),
                json!({"id": "wait:s", "category": "wait", "atMs": 100}),
                json!({"id": "blocker:s:merged", "category": "next-stack", "atMs": 100}),
            ]),
        );
        let found = waking(meta.path(), "w1");

        assert_eq!(
            found.iter().map(|event| event.class).collect::<Vec<_>>(),
            [
                WakeClass::Check,
                WakeClass::Task,
                WakeClass::Task,
                WakeClass::Task
            ]
        );
        assert_eq!(
            found.iter().map(|event| event.unblock).collect::<Vec<_>>(),
            [false, false, true, true]
        );
        assert!(note(meta.path(), "w2", "conflict", true).is_some());
        assert!(note(meta.path(), "w2", "ci-failure", false).is_some());
        assert_eq!(
            waking(meta.path(), "w2")
                .iter()
                .map(|event| event.fresh)
                .collect::<Vec<_>>(),
            [true, false]
        );
        assert_eq!(
            [200, 100 + 24 * 60 * 60 * 1000].map(|now| found[0].is_recent(now)),
            [true, false]
        );
    }

    fn ring(meta: &Path, turns: &Value) {
        fs::create_dir_all(meta.join("turn")).unwrap();
        fs::write(meta.join("turn/w1.ring.json"), turns.to_string()).unwrap();
    }

    fn turns_of(meta: &Path) -> Vec<Option<u64>> {
        events(&path(meta, "w1"))
            .iter()
            .map(|event| event.get("turnAt").and_then(Value::as_u64))
            .collect()
    }

    #[rstest]
    #[case::running(json!([{"at": 3}]), Some(3))]
    #[case::stopped(json!([{"at": 3, "end": {}}]), None)]
    #[case::no_turns(json!([]), None)]
    fn a_delivery_records_the_running_turn(#[case] turns: Value, #[case] want: Option<u64>) {
        let meta = tempfile::tempdir().unwrap();
        ring(meta.path(), &turns);
        seed(meta.path(), &json!([event("a", 1, "one")]));

        delivered(meta.path(), "w1");

        assert_eq!(turns_of(meta.path()), [want]);
    }

    #[test]
    fn a_prompt_claims_only_what_a_session_start_delivered() {
        let meta = tempfile::tempdir().unwrap();
        let read = |id: &str, route: &str, at: u64| {
            let mut one = event(id, 1, id);
            one["route"] = json!(route);
            one["readAtMs"] = json!(at);
            one
        };
        seed(
            meta.path(),
            &json!([
                read("woke", "wake", 20),
                read("older", "wake", 5),
                read("called", "tool-call", 20)
            ]),
        );
        ring(
            meta.path(),
            &json!([{"at": 1, "end": {}, "endedAt": 10}, {"at": 30}]),
        );

        claim_turn(meta.path(), "w1", &SystemPace);

        assert_eq!(turns_of(meta.path()), [Some(30), None, None]);
    }

    #[test]
    fn only_the_peeked_events_are_marked_read() {
        let meta = tempfile::tempdir().unwrap();
        seed(meta.path(), &json!([event("a", 2, "first")]));
        let peeked = peek_unread(meta.path(), "w1", 1000, UNVOUCHED).unwrap();
        seed(
            meta.path(),
            &json!([event("a", 2, "first"), event("b", 1, "late")]),
        );

        assert!(mark_read(meta.path(), "w1", &peeked.ids, &SystemPace, 5));

        assert_eq!(
            take_unread(
                meta.path(),
                "w1",
                (
                    Delivery {
                        limit: 1000,
                        now_ms: 9,
                        route: &|_| Route::ToolCall
                    },
                    UNVOUCHED
                ),
                &SystemPace
            )
            .unwrap()
            .as_deref(),
            Some("[info] late")
        );
    }

    #[test]
    fn a_rewrite_keeps_messages_and_events_it_does_not_understand() {
        let meta = tempfile::tempdir().unwrap();
        let held = |id: &str, category: &str| json!({"id": id, "category": category, "priority": 1, "atMs": 1, "summary": "s", "body": "", "new": 1});
        seed(
            meta.path(),
            &json!([held("a", "later-kind"), held("b", "message")]),
        );

        assert!(update(meta.path(), "w1", &SystemPace, |all| all));

        assert_eq!(
            events(&path(meta.path(), "w1")),
            [held("b", "message"), held("a", "later-kind")]
        );
    }

    #[test]
    fn an_event_is_written_in_the_typescript_key_order() {
        let meta = tempfile::tempdir().unwrap();
        let mut event = Event::check_result(
            "check-result:b:x".into(),
            5,
            "sum".into(),
            "body".into(),
            Some("/r.txt".into()),
        )
        .from_sender("check-queue");
        event.attempts = Some(1);

        assert!(update(meta.path(), "w1", &SystemPace, |_| vec![
            event.clone()
        ]));

        assert_eq!(
            fs::read_to_string(path(meta.path(), "w1")).unwrap(),
            "{\"events\":[{\"id\":\"check-result:b:x\",\"category\":\"check-result\",\"priority\":3,\"atMs\":5,\"summary\":\"sum\",\"body\":\"body\",\"reportPath\":\"/r.txt\",\"attempts\":1,\"sender\":\"check-queue\"}]}\n"
        );
        assert_eq!(read(meta.path(), "w1"), [event]);
    }

    #[test]
    fn an_emptied_inbox_removes_its_file() {
        let meta = tempfile::tempdir().unwrap();
        seed(meta.path(), &json!([event("a", 6, "s")]));

        assert!(update(meta.path(), "w1", &SystemPace, |_| Vec::new()));

        assert!(!path(meta.path(), "w1").exists());
    }

    #[test]
    fn a_once_event_is_pushed_once() {
        let meta = tempfile::tempdir().unwrap();
        let once = Once {
            id: "blocker:t:merged",
            category: "next-stack",
            priority: 5,
            summary: "your blocker merged",
            body: "carry on",
            sender: "watch",
        };

        let pushed = [(), ()].map(|()| push_once(meta.path(), "w1", &once, &SystemPace));

        assert_eq!(pushed, [true, true]);
        assert_eq!(
            take_unread(
                meta.path(),
                "w1",
                (
                    Delivery {
                        limit: 1000,
                        now_ms: 9,
                        route: &|_| Route::ToolCall
                    },
                    UNVOUCHED
                ),
                &SystemPace
            )
            .unwrap()
            .as_deref(),
            Some(
                "[next-stack] your blocker merged\nacknowledge: overbridge inbox ack blocker:t:merged\ncarry on"
            )
        );
    }

    #[test]
    fn leaves_what_does_not_fit_unread() {
        let meta = tempfile::tempdir().unwrap();
        seed(
            meta.path(),
            &json!([event("a", 1, "one"), event("b", 2, "two")]),
        );

        let take = || {
            take_unread(
                meta.path(),
                "w1",
                (
                    Delivery {
                        limit: 12,
                        now_ms: 9,
                        route: &|_| Route::ToolCall,
                    },
                    UNVOUCHED,
                ),
                &SystemPace,
            )
            .unwrap()
        };

        assert_eq!(take().as_deref(), Some("[info] one"));
        assert_eq!(take().as_deref(), Some("[info] two"));
    }

    #[test]
    fn each_delivery_stores_its_route() {
        let meta = tempfile::tempdir().unwrap();
        let first = note(meta.path(), "w1", "info", false).unwrap();

        take_unread(
            meta.path(),
            "w1",
            (
                Delivery {
                    limit: 1000,
                    now_ms: 9,
                    route: &|_| Route::TurnEnd,
                },
                UNVOUCHED,
            ),
            &SystemPace,
        )
        .unwrap();
        let second = note(meta.path(), "w1", "info", false).unwrap();
        assert!(mark_read(
            meta.path(),
            "w1",
            std::slice::from_ref(&second),
            &SystemPace,
            10
        ));

        let got: Vec<_> = read(meta.path(), "w1")
            .into_iter()
            .map(|event| (event.id, event.route))
            .collect();

        assert_eq!(
            got,
            [
                (first, Some("turn-end".to_owned())),
                (second, Some("wait".to_owned()))
            ]
        );
    }

    #[test]
    fn a_write_trims_the_oldest_read_events_and_never_adds_one_again() {
        let meta = tempfile::tempdir().unwrap();
        let read: Vec<Value> = (0..52)
            .map(|at| {
                let mut old = event(&format!("e{at}"), 6, "old");
                old["readAtMs"] = json!(at);
                old
            })
            .chain([event("unread", 6, "new")])
            .collect();
        seed(meta.path(), &json!(read));
        let once = Once {
            id: "e0",
            category: "info",
            priority: 6,
            summary: "again",
            body: "",
            sender: "watch",
        };

        assert!(update(meta.path(), "w1", &SystemPace, |all| all));
        assert!(push_once(meta.path(), "w1", &once, &SystemPace));
        assert!(update(meta.path(), "w1", &SystemPace, |mut all| {
            all.extend(Event::new(
                "e1".to_owned(),
                "info",
                1,
                "again".to_owned(),
                String::new(),
            ));
            all
        }));

        let ids: Vec<String> = read_ids(meta.path());
        assert_eq!(
            (ids.len(), ids[0].as_str(), ids[50].as_str()),
            (51, "e2", "unread")
        );
        assert_eq!(read_with_trimmed(meta.path(), "w1").1, 2);
        assert!(holds(meta.path(), "w1", "e0") && holds(meta.path(), "w1", "e1"));
        assert_eq!(holds_unread(meta.path(), "w1", "e0"), false);
    }

    fn read_ids(meta: &Path) -> Vec<String> {
        read(meta, "w1").into_iter().map(|event| event.id).collect()
    }

    #[test]
    fn the_remembered_ids_are_bounded_and_the_count_is_not() {
        let removed = (0..1002).map(|at| format!("e{at}")).collect();

        let got = Trimmed::default().with(removed);

        assert_eq!(
            (got.count, got.ids.len(), got.ids[0].as_str()),
            (1002, 1000, "e2")
        );
    }

    #[test]
    fn an_old_event_reads_without_sender_or_route() {
        let meta = tempfile::tempdir().unwrap();
        fs::create_dir_all(meta.path().join("inbox")).unwrap();
        fs::write(
            path(meta.path(), "w1"),
            r#"{"events":[{"id":"a","category":"info","priority":6,"atMs":1,"summary":"s","body":"","readAtMs":2}]}"#,
        )
        .unwrap();

        let got = read(meta.path(), "w1");

        assert_eq!(got.len(), 1);
        assert_eq!(
            (
                got[0].sender.clone(),
                got[0].route.clone(),
                got[0].read_at_ms
            ),
            (None, None, Some(2))
        );
    }
}
