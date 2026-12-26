//! The badge of an orchestration tab: one icon per row it lists.

use ob_sidebar::{BadgeIcon, QueueView, TabBadge};
use serde_json::Value;

use ob_view::Silence;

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

/// A meta folder cache file, by name.
type Read<'a> = dyn Fn(&str) -> Option<Value> + 'a;
type Worklist<'a> = dyn Fn() -> Option<Value> + 'a;
type List<'a> = dyn Fn(&str) -> Option<Value> + 'a;
/// Current silence store and mentions.
type Silences<'a> = dyn Fn() -> Silence + 'a;
/// None when unreadable.
type Requests<'a> = dyn Fn() -> Option<Waiting> + 'a;
/// Local reviews waiting; none when the state is unreadable.
type Reviews<'a> = dyn Fn() -> Option<usize> + 'a;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waiting {
    pub count: usize,
    /// How many of them come from a turn with outside text.
    pub tainted: usize,
}

pub struct BadgeSources<'a> {
    pub read: Box<Read<'a>>,
    pub worklist: Box<Worklist<'a>>,
    pub list: Box<List<'a>>,
    pub silence: Box<Silences<'a>>,
    pub requests: Box<Requests<'a>>,
    pub reviews: Box<Reviews<'a>>,
}

impl std::fmt::Debug for BadgeSources<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("BadgeSources").finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct TabBadges<'a> {
    sources: BadgeSources<'a>,
}

impl<'a> TabBadges<'a> {
    #[must_use]
    pub const fn new(sources: BadgeSources<'a>) -> Self {
        Self { sources }
    }

    /// A tab with no list has none; @perf shows the check queue.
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

    fn rows(&self, kind: &str) -> Option<Vec<Value>> {
        let raw = (self.sources.list)(kind)?;

        raw.get("rows").and_then(Value::as_array).cloned()
    }

    /// A row with no URL cannot be silenced, so it counts.
    fn loud(silence: &Silence, row: &Value) -> bool {
        !silence.is_silenced(row)
    }

    /// For `prs` or `reviews`.
    fn list(&self, kind: &str) -> Option<TabBadge> {
        let rows = self.rows(kind)?;
        let silence = (self.sources.silence)();
        let loud = rows.iter().filter(|row| Self::loud(&silence, row));

        if kind == "prs" {
            return Some(stage_badge(loud));
        }

        Some(from_icons(
            loud.filter(|row| row.is_object())
                .filter(|row| row.get("reviewRequested").and_then(Value::as_bool) != Some(false))
                .map(health_icon)
                .collect(),
        ))
    }

    /// Open, unsilenced items; a done item needs nothing.
    fn work(&self) -> Option<TabBadge> {
        let held = (self.sources.worklist)()?;
        let rows: Vec<Value> = held
            .get("rows")
            .and_then(Value::as_array)?
            .iter()
            .filter(|row| is_work_row(row))
            .cloned()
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
        each_color: false,
    }
}

/// The PR's worst health.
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

/// Where my PR stands; none for a merged row, which waits on nothing.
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

/// `@prs`: an icon per PR by stage, a count per stage as status.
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

/// My PRs by stage, then the reviews asked of me as one count.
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

/// A ticket key such as `ENG-12`.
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

/// How blockers name an item: its id if a ticket key, else `<repo>#<id>`.
fn key_of(row: &Value) -> Option<String> {
    let id = word(row, "id")?;

    if is_ticket(id) {
        Some(id.to_owned())
    } else {
        Some(format!("{}#{id}", word(row, "repo")?))
    }
}

/// Blocked asks for change, in progress waits, ready is ready.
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

/// A warning icon for a request from a turn with outside text.
fn requests_badge(waiting: Waiting) -> TabBadge {
    let clean = waiting.count.saturating_sub(waiting.tainted);
    let mut icons = vec![icon(ALERT, None, "red", 0); waiting.tainted];

    icons.extend(vec![icon(HAND, None, "yellow", 1); clean]);

    from_icons(icons)
}

fn local_review_badge(count: usize) -> TabBadge {
    from_icons(vec![icon(HAND, None, "purple", 1); count])
}

/// An icon per running check, then per waiting, a heavy one purple after its light ones; none when
/// the queue is empty.
fn checks_badge(queue: &QueueView) -> Option<TabBadge> {
    let states = [
        (&queue.running, SYNC, "yellow", 0),
        (&queue.waiting, HOURGLASS, "grey", 1),
    ];
    let mut icons = Vec::new();

    for (tickets, glyph, light, rank) in states {
        let heavy = tickets.iter().filter(|ticket| ticket.heavy).count();

        icons.extend(vec![
            icon(glyph, None, light, rank);
            tickets.len().saturating_sub(heavy)
        ]);
        icons.extend(vec![icon(glyph, None, "purple", rank); heavy]);
    }

    let heavy = queue
        .running
        .iter()
        .chain(&queue.waiting)
        .any(|ticket| ticket.heavy);

    (!icons.is_empty()).then(|| TabBadge {
        each_color: heavy,
        ..from_icons(icons)
    })
}
