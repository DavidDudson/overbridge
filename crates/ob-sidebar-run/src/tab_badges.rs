//! The badge of an orchestration tab: what the tab lists as one icon per row (`readBadge` of `src/tab-badge-read.ts`, and
//! `src/my-badges.ts`).

use ob_sidebar::{BadgeIcon, QueueView, TabBadge};
use serde_json::Value;

use crate::silence::Silence;

const OK: &str = "\u{f05e0}";
const ALERT: &str = "\u{f0028}";
const FAIL: &str = "\u{f0159}";
const PENDING: &str = "\u{f0996}";
const UNKNOWN: &str = "\u{f0766}";
const FLASH: &str = "\u{f0241}";
const FIRE: &str = "\u{f0238}";
const SYNC: &str = "\u{f04e6}";
const REVIEW: &str = "\u{f0208}";
const QUEUE: &str = "\u{f052b}";
const COMMENTS: &str = "\u{f0188}";
const HOURGLASS: &str = "\u{f051f}";
const HAND: &str = "\u{f0e47}";
const BRANCH_SYNC: &str = "\u{f14ce}";

/// A cache file of the meta folder, by name.
type Read<'a> = dyn Fn(&str) -> Option<Value> + 'a;
/// The silence store and mentions as they are now.
type Silences<'a> = dyn Fn() -> Silence + 'a;
/// The requests waiting on the user, or none when they cannot be read.
type Requests<'a> = dyn Fn() -> Option<Waiting> + 'a;
/// How many local reviews wait on the user, or none when the state cannot be read.
type Reviews<'a> = dyn Fn() -> Option<usize> + 'a;

/// The requests the user has to decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waiting {
    pub count: usize,
    /// How many of them come from a turn with outside text.
    pub tainted: usize,
}

/// What the badges read.
pub struct BadgeSources<'a> {
    pub read: Box<Read<'a>>,
    pub silence: Box<Silences<'a>>,
    pub requests: Box<Requests<'a>>,
    pub reviews: Box<Reviews<'a>>,
}

impl std::fmt::Debug for BadgeSources<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("BadgeSources").finish_non_exhaustive()
    }
}

/// Reads the badge of each orchestration tab.
#[derive(Debug)]
pub struct TabBadges<'a> {
    sources: BadgeSources<'a>,
}

impl<'a> TabBadges<'a> {
    #[must_use]
    pub const fn new(sources: BadgeSources<'a>) -> Self {
        Self { sources }
    }

    /// The badge of `tab`; a tab with no list has none, and @perf shows the check queue it holds.
    #[must_use]
    pub fn read(&self, tab: &str, queue: Option<&QueueView>) -> Option<TabBadge> {
        match tab {
            "@prs" => panel(self.list("prs"), self.list("reviews")),
            "@work" => self.work(),
            "@requests" => (self.sources.requests)().map(requests_badge),
            "@local-review" => (self.sources.reviews)().map(local_review_badge),
            "@perf" => queue.and_then(checks_badge),
            _ => None,
        }
    }

    fn rows(&self, file: &str) -> Option<Vec<Value>> {
        let raw = (self.sources.read)(file)?;

        raw.get("rows").and_then(Value::as_array).cloned()
    }

    /// Whether the row counts: one with no URL cannot be silenced.
    fn loud(silence: &Silence, row: &Value) -> bool {
        !silence.is_silenced(row)
    }

    /// The badge of a PR list tab (`prs` or `reviews`).
    fn list(&self, kind: &str) -> Option<TabBadge> {
        let rows = self.rows(&format!("prlist-{kind}.json"))?;
        let silence = (self.sources.silence)();
        let loud = rows.iter().filter(|row| Self::loud(&silence, row));

        if kind == "prs" {
            return Some(stage_badge(loud));
        }

        Some(from_icons(
            loud.filter(|row| row.is_object())
                .map(health_icon)
                .collect(),
        ))
    }

    /// The open items that are not silenced: a done item needs nothing.
    fn work(&self) -> Option<TabBadge> {
        let rows: Vec<Value> = self
            .rows("worklist.json")?
            .into_iter()
            .filter(is_work_row)
            .collect();
        let statuses: Vec<(String, &str)> = rows
            .iter()
            .filter_map(|row| Some((key_of(row)?, word(row, "status")?)))
            .collect();
        let silence = (self.sources.silence)();
        let icons = rows
            .iter()
            .filter(|row| word(row, "status") != Some("done") && Self::loud(&silence, row))
            .map(|row| work_icon(row, &statuses))
            .collect();

        Some(from_icons(icons))
    }
}

fn word<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

fn flag(row: &Value, key: &str) -> bool {
    row.get(key).and_then(Value::as_bool) == Some(true)
}

fn icon(glyph: &str, alt: Option<&str>, color: &str, rank: i64) -> BadgeIcon {
    BadgeIcon {
        icon: glyph.to_owned(),
        alt: alt.map(str::to_owned),
        color: color.to_owned(),
        rank,
    }
}

fn from_icons(mut icons: Vec<BadgeIcon>) -> TabBadge {
    icons.sort_by_key(|badge| badge.rank);

    TabBadge {
        count: u64::try_from(icons.len()).unwrap_or(0),
        icons,
        summary: None,
        at: None,
    }
}

/// The worst thing about a PR as a badge icon (`healthOf` and `HEALTH_LOOK`).
fn health_icon(row: &Value) -> BadgeIcon {
    let ci =
        word(row, "ci").filter(|state| ["success", "failure", "pending", "none"].contains(state));
    let decision = word(row, "decision");

    if word(row, "mergeable") == Some("CONFLICTING") {
        icon(FLASH, Some(FIRE), "red", 0)
    } else if decision == Some("CHANGES_REQUESTED") {
        icon(ALERT, Some(ALERT), "red", 1)
    } else if ci == Some("failure") {
        icon(FAIL, Some(FAIL), "red", 2)
    } else if flag(row, "draft") {
        icon(UNKNOWN, Some(UNKNOWN), "grey", 4)
    } else if ci == Some("pending") || decision == Some("REVIEW_REQUIRED") {
        icon(PENDING, Some(PENDING), "yellow", 3)
    } else {
        icon(OK, Some(OK), "green", 5)
    }
}

/// Where one of my PRs stands, as its icon (`stageOf` and `STAGE_LOOK`); none for a merged row, which waits on nothing.
fn stage_icon(row: &Value) -> Option<BadgeIcon> {
    if !row.is_object() || flag(row, "merged") {
        return None;
    }
    let ci =
        word(row, "ci").filter(|state| ["success", "failure", "pending", "none"].contains(state));
    let decision = word(row, "decision");
    let merge_state = word(row, "mergeState");
    let human_threads = row.get("humanThreads").and_then(Value::as_i64).unwrap_or(0);

    Some(if flag(row, "queued") {
        icon(QUEUE, None, "blue", 8)
    } else if word(row, "mergeable") == Some("CONFLICTING") || merge_state == Some("DIRTY") {
        icon(FLASH, Some(FIRE), "red", 0)
    } else if ci == Some("failure") {
        icon(FAIL, None, "red", 1)
    } else if decision == Some("CHANGES_REQUESTED") || human_threads > 0 {
        icon(ALERT, None, "red", 2)
    } else if merge_state == Some("BEHIND") {
        icon(BRANCH_SYNC, None, "yellow", 3)
    } else if flag(row, "draft") {
        icon(UNKNOWN, None, "grey", 4)
    } else if ci == Some("pending") {
        icon(PENDING, None, "yellow", 5)
    } else if decision == Some("REVIEW_REQUIRED") || merge_state == Some("BLOCKED") {
        icon(REVIEW, None, "yellow", 6)
    } else {
        icon(OK, None, "green", 7)
    })
}

/// The `@prs` badge: one icon per PR by stage, and a count per stage as its status line.
fn stage_badge<'a>(rows: impl Iterator<Item = &'a Value>) -> TabBadge {
    let mut badge = from_icons(rows.filter_map(stage_icon).collect());
    let mut counts: Vec<(&str, usize)> = Vec::new();

    for listed in &badge.icons {
        match counts.iter_mut().find(|(glyph, _)| *glyph == listed.icon) {
            Some((_, seen)) => *seen = seen.saturating_add(1),
            None => counts.push((&listed.icon, 1)),
        }
    }
    let summary = counts
        .iter()
        .map(|(glyph, seen)| format!("{glyph}{seen}"))
        .collect::<Vec<_>>()
        .join(" ");

    if !summary.is_empty() {
        badge.summary = Some(summary);
    }

    badge
}

/// The Pull Requests tab's badge: my PRs by stage, then the reviews asked of me as one count.
fn panel(prs: Option<TabBadge>, reviews: Option<TabBadge>) -> Option<TabBadge> {
    let (Some(prs), Some(reviews)) = (&prs, &reviews) else {
        return prs.or(reviews);
    };
    let mut icons = prs.icons.clone();

    icons.extend(reviews.icons.iter().cloned());
    let mut badge = from_icons(icons);
    let asked = (reviews.count > 0).then(|| format!("{COMMENTS}{}", reviews.count));
    let summary = [prs.summary.clone(), asked]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");

    if !summary.is_empty() {
        badge.summary = Some(summary);
    }

    Some(badge)
}

fn is_strings(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_array)
        .is_some_and(|items| items.iter().all(Value::is_string))
}

/// Whether a cached row is a work item (`isWorkRow`).
fn is_work_row(row: &Value) -> bool {
    let text = |key: &str| word(row, key).is_some();
    let optional = |key: &str, ok: fn(&Value) -> bool| row.get(key).is_none_or(ok);

    ["repo", "id", "title", "url", "updatedAt"]
        .iter()
        .all(|key| text(key))
        && word(row, "status")
            .is_some_and(|status| ["todo", "in-progress", "blocked", "done"].contains(&status))
        && is_strings(row.get("blockedBy"))
        && is_strings(row.get("labels"))
        && optional("repos", |repos| is_strings(Some(repos)))
        && ["parent", "epic", "epicTitle", "type"]
            .iter()
            .all(|key| optional(key, Value::is_string))
        && optional("priority", Value::is_number)
}

/// Whether an id is a ticket key such as `ENG-12`.
fn is_ticket(id: &str) -> bool {
    let Some((head, tail)) = id.split_once('-') else {
        return false;
    };

    head.chars()
        .next()
        .is_some_and(|first| first.is_ascii_uppercase())
        && head
            .chars()
            .all(|found| found.is_ascii_uppercase() || found.is_ascii_digit() || found == '_')
        && !tail.is_empty()
        && tail.chars().all(|found| found.is_ascii_digit())
}

/// How blockers name an item: its own id when that is a ticket key, else `<repo>#<id>` (`keyOf`).
fn key_of(row: &Value) -> Option<String> {
    let id = word(row, "id")?;

    if is_ticket(id) {
        Some(id.to_owned())
    } else {
        Some(format!("{}#{id}", word(row, "repo")?))
    }
}

/// An item's health as a badge icon: blocked asks for change, in progress waits, a ready one is ready (`workHealth`).
fn work_icon(row: &Value, statuses: &[(String, &str)]) -> BadgeIcon {
    let status = word(row, "status").unwrap_or("todo");
    let ready = status == "todo"
        && row
            .get("blockedBy")
            .and_then(Value::as_array)
            .is_some_and(|blockers| {
                blockers.iter().filter_map(Value::as_str).all(|blocker| {
                    statuses
                        .iter()
                        .any(|(key, found)| key == blocker && *found == "done")
                })
            });

    match (status, ready) {
        ("blocked", _) => icon(ALERT, Some(ALERT), "red", 1),
        ("done", _) | (_, true) => icon(OK, Some(OK), "green", 5),
        ("in-progress", _) => icon(PENDING, Some(PENDING), "yellow", 3),
        _ => icon(UNKNOWN, Some(UNKNOWN), "grey", 4),
    }
}

/// One icon per request waiting: a warning for one from a turn with outside text.
fn requests_badge(waiting: Waiting) -> TabBadge {
    let clean = waiting.count.saturating_sub(waiting.tainted);
    let mut icons = vec![icon(ALERT, None, "red", 0); waiting.tainted];

    icons.extend(vec![icon(HAND, None, "yellow", 1); clean]);

    from_icons(icons)
}

fn local_review_badge(count: usize) -> TabBadge {
    from_icons(vec![icon(HAND, None, "purple", 1); count])
}

/// The @perf card's badge: an icon per running check, then one per waiting check; none when the queue is empty.
fn checks_badge(queue: &QueueView) -> Option<TabBadge> {
    let mut icons = vec![icon(SYNC, None, "yellow", 0); queue.running.len()];

    icons.extend(vec![icon(HOURGLASS, None, "grey", 1); queue.waiting.len()]);

    (!icons.is_empty()).then(|| from_icons(icons))
}
