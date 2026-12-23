//! One workspace's card from what its readers found (`workspaceEntry`, `cacheFields`, `recordFields`, `busyFields` and `guardedEntry` of `src/sidebar.ts`).

use ob_proto::agent::AgentState;
use ob_state::{Gauge, Headline, card_id};
use serde::Deserialize;

use crate::cache::{cache_is_stale, card_label, fault_entry};
use crate::entry::{Entry, Section};
use crate::links::{Link, prs_of, stacks_of};
use crate::reap::HostError;

/// The mark an admin workspace's label starts with.
const ADMIN_MARK: &str = "[admin]";

/// The fields of a workspace's top cache that a card reads.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopCache {
    #[serde(flatten)]
    pub head: Headline,
    /// Epoch ms the cache was written.
    #[serde(default)]
    pub at: Option<f64>,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub priority_icon: Option<String>,
}

/// What the readers found for one workspace before its card is built.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CardFacts {
    pub cache: TopCache,
    /// Why the top cache could not be read.
    pub cache_fault: Option<String>,
    /// The workspace is an admin one.
    pub admin: bool,
    /// The card line of a review environment.
    pub review_line: Option<String>,
    /// The workspace's task counts, ready to draw.
    pub tasks: Option<String>,
    /// Epoch ms the facts were read at, which the cache age is judged against.
    pub now_ms: f64,
    /// The note of the last local review; empty for none.
    pub local_note: String,
    /// The draft-PR icebox suggestion, read only from a cache with no fault.
    pub idle_hint: Option<String>,
    pub remove_error: Option<String>,
    pub removal_blocked: Option<String>,
    pub cleanup: Option<String>,
    pub local_review: Option<String>,
    pub priority_stuck: bool,
    pub asleep: bool,
}

/// What a card asks of the world besides the facts. Each call may fail for one workspace without costing the others.
pub trait CardSource {
    /// The card of a tab from its agent's record: glyph, state, proposals and what the agent is doing.
    ///
    /// # Errors
    /// When the agent's files cannot be read.
    fn entry_for(&self, tab: &str, section: Section, label: &str) -> Result<Entry, HostError>;
    /// The context window use of a working card.
    ///
    /// # Errors
    /// When the session's transcript cannot be read.
    fn gauge(&self, ws: &str) -> Result<Option<Gauge>, HostError>;
    /// Whether a working card runs a command that is not a check.
    ///
    /// # Errors
    /// When the process table cannot be read.
    fn tooling(&self, ws: &str) -> Result<bool, HostError>;
}

/// `value` unless it is empty: the card's `when`, which leaves a field alone when its value is none.
fn set(field: &mut Option<String>, value: Option<&str>) {
    if let Some(text) = value.filter(|text| !text.is_empty()) {
        *field = Some(text.to_owned());
    }
}

/// `entry`'s card fields that come from the top cache: its fault, age, links and hints.
fn cache_fields(entry: &mut Entry, facts: &CardFacts) {
    let faulty = facts.cache_fault.is_some();
    let stacks = stacks_of(&facts.cache.links);
    let prs = prs_of(&facts.cache.links);

    if let Some(id) = card_id(&facts.cache.head) {
        entry.item_id = Some(id);
    }

    entry.stale = !faulty && cache_is_stale(facts.cache.at, facts.now_ms);

    if !stacks.is_empty() {
        entry.stacks = stacks;
    }

    if !prs.is_empty() {
        entry.prs = prs;
    }

    set(&mut entry.fault, facts.cache_fault.as_deref());

    if !faulty {
        set(&mut entry.idle_hint, facts.idle_hint.as_deref());
        set(
            &mut entry.priority_icon,
            facts.cache.priority_icon.as_deref(),
        );
    }
}

/// `entry`'s card fields of the workspace record: a failed removal, a cleanup mark, a local review, the priority and sleep flags.
fn record_fields(entry: &mut Entry, facts: &CardFacts) {
    set(&mut entry.error, facts.remove_error.as_deref());
    set(&mut entry.blocked, facts.removal_blocked.as_deref());
    set(&mut entry.cleanup, facts.cleanup.as_deref());
    set(&mut entry.local_review, facts.local_review.as_deref());
    set(&mut entry.tasks, facts.tasks.as_deref());
    entry.marks.priority_stuck |= facts.priority_stuck;
    entry.marks.asleep |= facts.asleep;
}

/// The card of workspace `ws`: a fault card when its record is malformed (`record_fault`), else its agent's card with what the
/// cache, the record and the review add.
///
/// # Errors
/// When the agent's record cannot be read; a failed gauge or tooling read costs only that field.
pub fn workspace_entry<S: CardSource>(
    ws: &str,
    section: Section,
    record_fault: Option<&str>,
    facts: &CardFacts,
    source: &S,
) -> Result<Entry, HostError> {
    if let Some(fault) = record_fault {
        return Ok(fault_entry(ws, section, fault, None));
    }

    let mut entry = source.entry_for(ws, section, &card_label(ws, &facts.cache.head))?;

    if facts.admin {
        entry.admin = true;
        entry.label = format!("{ADMIN_MARK} {}", entry.label);
    }

    if entry.state == Some(AgentState::Busy) {
        entry.gauge = source.gauge(ws)?;
        entry.tooling = source.tooling(ws)?;
    }

    cache_fields(&mut entry, facts);
    set(&mut entry.task, facts.review_line.as_deref());
    set(&mut entry.local_note, Some(facts.local_note.as_str()));
    record_fields(&mut entry, facts);

    Ok(entry)
}

/// `built`'s card, or a fault card when it failed, so one bad tab never costs the whole list.
#[must_use]
pub fn guarded_entry(
    tab: &str,
    section: Section,
    label: Option<&str>,
    built: Result<Entry, HostError>,
) -> Entry {
    built.unwrap_or_else(|HostError(why)| fault_entry(tab, section, &why, label))
}

/// `last review: 3 findings, 2 fixed, 4m ago` for the card; empty with no review.
#[must_use]
pub fn review_note(review: Option<(f64, u64, Option<u64>)>, now_ms: f64) -> String {
    let Some((at, findings, fixed)) = review else {
        return String::new();
    };
    let mins = ((now_ms - at) / 60_000.0).round().max(0.0);
    let age = if mins < 60.0 {
        format!("{mins}m")
    } else if mins < 1440.0 {
        format!("{}h", (mins / 60.0).round())
    } else {
        format!("{}d", (mins / 1440.0).round())
    };
    let fixed = fixed.map_or_else(String::new, |count| format!(", {count} fixed"));
    let plural = if findings == 1 { "" } else { "s" };

    format!("last review: {findings} finding{plural}{fixed}, {age} ago")
}
