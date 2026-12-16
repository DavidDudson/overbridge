//! Tickets in `<meta>/check-queue/` and the order they queue in (`src/check-queue.ts`, `src/check-priority.ts`).

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Where a held check keeps its pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketHold {
    pub stamp: String,
    pub pass_dir: String,
}

/// One queued or running check. Only its owner writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ticket {
    /// The `overbridge check` process that owns the ticket.
    pub pid: i64,
    #[serde(default)]
    pub ws: String,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub command: String,
    pub queued_at_ms: i64,
    /// The workspace's class when it was queued; a ticket with no `rank` comes from an older overbridge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// A compile or whole-suite run: it counts against `heavy-max-parallel`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heavy: Option<bool>,
    /// Group leader of the running command, once it has the turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_pid: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_since_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<TicketHold>,
}

impl Ticket {
    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.run_pid.is_some()
    }

    #[must_use]
    pub fn is_heavy(&self) -> bool {
        self.heavy == Some(true)
    }
}

/// Zero-padded so the file names sort in queue order.
#[must_use]
pub fn ticket_name(item: &Ticket) -> String {
    format!("{:015}-{}.json", item.queued_at_ms, item.pid)
}

/// Sort keys the check queue view set, by ticket file name.
pub type QueueOverrides = BTreeMap<String, f64>;

const CLASS_SPAN_MS: f64 = 1e14;

#[expect(
    clippy::cast_precision_loss,
    reason = "the TypeScript side computes the same key in f64"
)]
#[must_use]
pub fn default_key(rank: u32, queued_at_ms: i64) -> f64 {
    f64::from(rank).mul_add(CLASS_SPAN_MS, queued_at_ms as f64)
}

/// No `.json` suffix, so reading tickets never reads it as one.
pub const OVERRIDES_FILE: &str = "order.state";

/// The overrides for sorting; none when the file is missing or unreadable, so a bad file only loses manual moves.
#[must_use]
pub fn read_overrides(dir: &Path) -> QueueOverrides {
    let parsed = std::fs::read_to_string(dir.join(OVERRIDES_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());

    match parsed {
        Some(serde_json::Value::Object(map)) => map
            .into_iter()
            .filter_map(|(key, value)| {
                value
                    .as_f64()
                    .filter(|count| count.is_finite())
                    .map(|count| (key, count))
            })
            .collect(),
        _ => QueueOverrides::new(),
    }
}

/// Queue order by time alone, as an older overbridge sorts.
#[must_use]
pub fn by_queue_order(left: &Ticket, right: &Ticket) -> Ordering {
    left.queued_at_ms
        .cmp(&right.queued_at_ms)
        .then(left.pid.cmp(&right.pid))
}

/// A ticket's place in the queue: the view's override, else its class rank and when it was queued.
#[must_use]
pub fn ticket_key(item: &Ticket, overrides: &QueueOverrides) -> f64 {
    overrides
        .get(&ticket_name(item))
        .copied()
        .unwrap_or_else(|| default_key(item.rank.unwrap_or(0), item.queued_at_ms))
}

/// The order every process agrees on.
#[derive(Debug, Clone, Copy)]
pub enum Comparator<'a> {
    /// By time alone.
    ByQueueOrder,
    /// By class, then time, under the overrides.
    Queue(&'a QueueOverrides),
}

impl Comparator<'_> {
    #[must_use]
    pub fn compare(self, left: &Ticket, right: &Ticket) -> Ordering {
        match self {
            Self::ByQueueOrder => by_queue_order(left, right),
            Self::Queue(overrides) => {
                // a difference, not a comparison, as the TypeScript side does: both lose the same precision
                let diff = ticket_key(left, overrides) - ticket_key(right, overrides);

                if diff < 0.0 {
                    Ordering::Less
                } else if diff > 0.0 {
                    Ordering::Greater
                } else {
                    by_queue_order(left, right)
                }
            }
        }
    }
}

/// While a ticket with no `rank` (an older overbridge) is queued, every process sorts by time; two orders at once
/// would leave each waiting on the other.
#[must_use]
pub fn comparator_for<'a>(tickets: &[Ticket], overrides: &'a QueueOverrides) -> Comparator<'a> {
    if tickets.iter().any(|item| item.rank.is_none()) {
        Comparator::ByQueueOrder
    } else {
        Comparator::Queue(overrides)
    }
}

/// The live tickets that sort ahead of `me`.
#[must_use]
pub fn ahead_of<'a>(me: &Ticket, live: &'a [Ticket], cmp: Comparator<'_>) -> Vec<&'a Ticket> {
    live.iter()
        .filter(|item| cmp.compare(item, me) == Ordering::Less)
        .collect()
}

/// The tickets ahead that `me` waits for: a light ticket skips heavy ones that wait on a full heavy slot, never one
/// that could start, so lights cannot starve it.
#[must_use]
pub fn blockers_of<'a>(
    me: &Ticket,
    live: &'a [Ticket],
    cmp: Comparator<'_>,
    slot_full: bool,
) -> Vec<&'a Ticket> {
    ahead_of(me, live, cmp)
        .into_iter()
        .filter(|item| me.is_heavy() || !item.is_heavy() || item.is_running() || !slot_full)
        .collect()
}

/// Every readable ticket in `dir`, in queue order. A torn or foreign file is skipped.
pub fn read_tickets(dir: &Path, overrides: &QueueOverrides) -> Vec<Ticket> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut tickets: Vec<Ticket> = entries
        .filter_map(Result::ok)
        .filter(|err| err.file_name().to_string_lossy().ends_with(".json"))
        .filter_map(|err| std::fs::read_to_string(err.path()).ok())
        .filter_map(|text| serde_json::from_str(&text).ok())
        .collect();

    let cmp = comparator_for(&tickets, overrides);
    tickets.sort_by(|left, right| cmp.compare(left, right));
    tickets
}

/// Tickets whose owner is alive, in queue order, and the ones left by dead owners.
pub fn split_queue(
    tickets: Vec<Ticket>,
    alive: impl Fn(i64) -> bool,
) -> (Vec<Ticket>, Vec<Ticket>) {
    tickets.into_iter().partition(|item| alive(item.pid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    pub(crate) fn ticket(pid: i64, queued_at_ms: i64, rank: Option<u32>) -> Ticket {
        Ticket {
            pid,
            ws: "ws".to_owned(),
            repo: "r".to_owned(),
            command: "c".to_owned(),
            queued_at_ms,
            priority: None,
            rank,
            icon: None,
            heavy: None,
            run_pid: None,
            running_since_ms: None,
            hold: None,
        }
    }

    fn order(tickets: &[Ticket], overrides: &QueueOverrides) -> Vec<i64> {
        let cmp = comparator_for(tickets, overrides);
        let mut sorted = tickets.to_vec();
        sorted.sort_by(|left, right| cmp.compare(left, right));
        sorted.iter().map(|item| item.pid).collect()
    }

    #[test]
    fn names_pad_to_fifteen_digits() {
        assert_eq!(
            ticket_name(&ticket(42, 1_700_000_000_123, Some(0))),
            "001700000000123-42.json"
        );
    }

    #[test]
    fn class_rank_beats_time() {
        let tickets = [ticket(1, 100, Some(1)), ticket(2, 200, Some(0))];
        assert_eq!(order(&tickets, &QueueOverrides::new()), vec![2, 1]);
    }

    #[test]
    fn same_class_sorts_by_time_then_pid() {
        let tickets = [
            ticket(3, 100, Some(0)),
            ticket(2, 100, Some(0)),
            ticket(1, 50, Some(0)),
        ];
        assert_eq!(order(&tickets, &QueueOverrides::new()), vec![1, 2, 3]);
    }

    #[test]
    fn override_moves_a_ticket() {
        let tickets = [ticket(1, 100, Some(0)), ticket(2, 200, Some(0))];
        let overrides = QueueOverrides::from([(ticket_name(&tickets[1]), 1.0)]);
        assert_eq!(order(&tickets, &overrides), vec![2, 1]);
    }

    #[test]
    fn an_unranked_ticket_sorts_everyone_by_time() {
        let tickets = [
            ticket(1, 100, Some(1)),
            ticket(2, 200, Some(0)),
            ticket(3, 300, None),
        ];
        assert_eq!(order(&tickets, &QueueOverrides::new()), vec![1, 2, 3]);
    }

    #[test]
    fn a_light_ticket_skips_a_heavy_one_held_by_a_full_slot() {
        let mut heavy = ticket(1, 100, Some(0));
        heavy.heavy = Some(true);
        let light = ticket(2, 200, Some(0));
        let live = [heavy, light.clone()];
        let overrides = QueueOverrides::new();
        let cmp = comparator_for(&live, &overrides);

        assert_eq!(blockers_of(&light, &live, cmp, true).len(), 0);
        assert_eq!(blockers_of(&light, &live, cmp, false).len(), 1);
    }

    #[test]
    fn reads_tickets_skipping_torn_and_foreign_files() {
        let dir = tempfile::tempdir().unwrap();
        let pred = dir.path();
        std::fs::write(
            pred.join("a.json"),
            r#"{"pid":2,"ws":"w","repo":"r","command":"c","queuedAtMs":200,"rank":0}"#,
        )
        .unwrap();
        std::fs::write(pred.join("b.json"), r#"{"pid":1,"ws":"w","repo":"r","command":"c","queuedAtMs":100,"rank":0,"runPid":9,"future":true}"#).unwrap();
        std::fs::write(pred.join("torn.json"), r#"{"pid":3,"queuedAt"#).unwrap();
        std::fs::write(
            pred.join("neg-rank.json"),
            r#"{"pid":4,"queuedAtMs":1,"rank":-1}"#,
        )
        .unwrap();
        std::fs::write(pred.join("order.state"), "{}").unwrap();

        let tickets = read_tickets(pred, &read_overrides(pred));

        assert_eq!(
            tickets.iter().map(|item| item.pid).collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(tickets.first().and_then(|item| item.run_pid), Some(9));
    }

    #[test]
    fn a_bad_overrides_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(OVERRIDES_FILE),
            r#"{"a.json":1,"b.json":"x"}"#,
        )
        .unwrap();
        assert_eq!(
            read_overrides(dir.path()),
            QueueOverrides::from([("a.json".to_owned(), 1.0)])
        );
        std::fs::write(dir.path().join(OVERRIDES_FILE), "[1]").unwrap();
        assert_eq!(read_overrides(dir.path()), QueueOverrides::new());
    }
}
