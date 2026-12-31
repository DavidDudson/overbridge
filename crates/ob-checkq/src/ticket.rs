//! Tickets in `<meta>/check-queue/` and the order they queue in.

use ob_fs::armada_priority::DEFAULT;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Where a held check keeps its pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hold {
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
    /// The priority of the workspace's armada; a ticket with none comes from an older overbridge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armada: Option<u32>,
    /// How far the workspace's work is from shipping (`ob_fs::closeness`); a ticket with none comes
    /// from an older overbridge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// A compile or whole-suite run: it counts against `heavy-max-parallel`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heavy: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_bytes: Option<u64>,
    /// Group leader of the running command, once it has the turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_pid: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_since_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Hold>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requeued_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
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
pub fn file_name(item: &Ticket) -> String {
    format!("{:015}-{}.json", item.queued_at_ms, item.pid)
}

/// Sort keys the check queue view set, by ticket file name.
pub type QueueOverrides = BTreeMap<String, i64>;

const CLASS_SPAN_MS: i64 = 100_000_000_000_000;
/// Room for 100 classes inside one armada priority.
const ARMADA_SPAN_MS: i64 = 100 * CLASS_SPAN_MS;

/// The wait one step further from shipping is worth: bounded, so later work always gets its turn.
const BEHIND_STEP_MS: i64 = 5 * 60 * 1000;

fn behind_offset(behind: Option<u32>) -> i64 {
    i64::from(behind.unwrap_or(0)).saturating_mul(BEHIND_STEP_MS)
}

/// How far an armada priority moves a ticket from where its class alone puts it.
fn armada_offset(priority: Option<u32>) -> i64 {
    i64::from(priority.unwrap_or(DEFAULT))
        .saturating_sub(i64::from(DEFAULT))
        .saturating_mul(ARMADA_SPAN_MS)
}

#[must_use]
pub fn default_key(rank: u32, queued_at_ms: i64) -> i64 {
    i64::from(rank)
        .saturating_mul(CLASS_SPAN_MS)
        .saturating_add(queued_at_ms)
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
            .filter_map(|(key, value)| value.as_i64().map(|count| (key, count)))
            .collect(),
        _ => QueueOverrides::new(),
    }
}

#[derive(Debug, Error)]
pub enum OverridesError {
    #[error("{}: {source}", path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(
        "{} is not valid ({source}); fix or delete it to move checks again",
        path.display()
    )]
    Invalid {
        path: PathBuf,
        source: serde_json::Error,
    },
}

#[expect(clippy::missing_errors_doc, reason = "the error text is shown as is")]
pub fn read_overrides_for_write(dir: &Path) -> Result<QueueOverrides, OverridesError> {
    let file = dir.join(OVERRIDES_FILE);
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(QueueOverrides::new()),
        Err(source) => return Err(OverridesError::Read { path: file, source }),
    };

    serde_json::from_str(&text).map_err(|source| OverridesError::Invalid { path: file, source })
}

#[expect(
    clippy::missing_errors_doc,
    reason = "the error is the file system's own"
)]
pub fn write_overrides(dir: &Path, overrides: &QueueOverrides) -> Result<(), ob_fs::FsError> {
    let text = serde_json::to_value(overrides).unwrap_or_default();

    ob_fs::write_atomic(&dir.join(OVERRIDES_FILE), format!("{text}\n").as_bytes())
}

/// Queue order by time alone, as an older overbridge sorts.
#[must_use]
pub fn by_queue_order(left: &Ticket, right: &Ticket) -> Ordering {
    left.queued_at_ms
        .cmp(&right.queued_at_ms)
        .then(left.pid.cmp(&right.pid))
}

/// A ticket's place in the queue: the view's override, else its armada priority, class rank and
/// when it was queued, put later the further its work is from shipping.
#[must_use]
pub fn sort_key(item: &Ticket, overrides: &QueueOverrides) -> i64 {
    overrides.get(&file_name(item)).copied().unwrap_or_else(|| {
        class_key(item)
            .saturating_add(armada_offset(item.armada))
            .saturating_add(behind_offset(item.behind))
    })
}

fn class_key(item: &Ticket) -> i64 {
    default_key(
        item.rank.unwrap_or(0),
        item.requeued_at_ms.unwrap_or(item.queued_at_ms),
    )
}

#[must_use]
pub fn lane_busy(item: &Ticket, live: &[Ticket]) -> bool {
    item.lane.is_some()
        && !item.is_running()
        && live.iter().any(|other| {
            other.pid != item.pid
                && other.lane == item.lane
                && (other.is_running()
                    || (other.queued_at_ms, other.pid) < (item.queued_at_ms, item.pid))
        })
}

#[must_use]
pub fn lane_running(item: &Ticket, live: &[Ticket]) -> bool {
    item.lane.is_some()
        && live
            .iter()
            .any(|other| other.is_running() && other.pid != item.pid && other.lane == item.lane)
}

/// The order every process agrees on.
#[derive(Debug, Clone, Copy)]
pub enum Comparator<'a> {
    /// By time alone.
    ByQueueOrder,
    /// By class, then time, under the overrides.
    ByClass(&'a QueueOverrides),
    /// By armada priority, then class, then time, under the overrides.
    Queue(&'a QueueOverrides),
    /// As `Queue`, with time weighed by closeness to shipping.
    Closest(&'a QueueOverrides),
}

impl Comparator<'_> {
    #[must_use]
    pub fn compare(self, left: &Ticket, right: &Ticket) -> Ordering {
        match self {
            Self::ByQueueOrder => by_queue_order(left, right),
            Self::ByClass(overrides) => {
                let key = |item: &Ticket| {
                    let moved = overrides.get(&file_name(item)).copied();

                    moved.unwrap_or_else(|| class_key(item))
                };

                key(left)
                    .cmp(&key(right))
                    .then_with(|| by_queue_order(left, right))
            }
            Self::Queue(overrides) => armada_key(left, overrides)
                .cmp(&armada_key(right, overrides))
                .then_with(|| by_queue_order(left, right)),
            Self::Closest(overrides) => sort_key(left, overrides)
                .cmp(&sort_key(right, overrides))
                .then_with(|| by_queue_order(left, right)),
        }
    }
}

fn armada_key(item: &Ticket, overrides: &QueueOverrides) -> i64 {
    let moved = overrides.get(&file_name(item)).copied();

    moved.unwrap_or_else(|| class_key(item).saturating_add(armada_offset(item.armada)))
}

/// The order the queued tickets allow.
///
/// While a ticket with no `rank` (an older overbridge) is queued, every process sorts by time, with
/// one with no `armada` by class, and with one with no `behind` without closeness: two orders at once
/// would leave each waiting on the other.
#[must_use]
pub fn comparator_for<'a>(tickets: &[Ticket], overrides: &'a QueueOverrides) -> Comparator<'a> {
    if tickets.iter().any(|item| item.rank.is_none()) {
        Comparator::ByQueueOrder
    } else if tickets.iter().any(|item| item.armada.is_none()) {
        Comparator::ByClass(overrides)
    } else if tickets.iter().any(|item| item.behind.is_none()) {
        Comparator::Queue(overrides)
    } else {
        Comparator::Closest(overrides)
    }
}

/// The live tickets that sort ahead of `me`.
#[must_use]
pub fn ahead_of<'a>(me: &Ticket, live: &'a [Ticket], cmp: Comparator<'_>) -> Vec<&'a Ticket> {
    live.iter()
        .filter(|item| cmp.compare(item, me) == Ordering::Less)
        .collect()
}

/// The tickets ahead that `me` waits for: a light ticket skips heavy ones held by a full heavy slot,
/// a full heavy lane or the memory floor, never one that could start, so lights cannot starve it.
#[must_use]
pub fn blockers_of<'a>(
    me: &Ticket,
    live: &'a [Ticket],
    cmp: Comparator<'_>,
    held: impl Fn(&Ticket) -> bool,
) -> Vec<&'a Ticket> {
    ahead_of(me, live, cmp)
        .into_iter()
        .filter(|item| item.is_running() || !lane_busy(item, live))
        .filter(|item| me.is_heavy() || !item.is_heavy() || item.is_running() || !held(item))
        .collect()
}

/// Every readable ticket in `dir`, in queue order. A torn or foreign file is skipped.
#[must_use]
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
#[must_use]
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
            armada: None,
            behind: None,
            kind: None,
            icon: None,
            heavy: None,
            peak_bytes: None,
            run_pid: None,
            running_since_ms: None,
            hold: None,
            lane: None,
            requeued_at_ms: None,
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
            file_name(&ticket(42, 1_700_000_000_123, Some(0))),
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
        let overrides = QueueOverrides::from([(file_name(&tickets[1]), 1)]);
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

        assert_eq!(blockers_of(&light, &live, cmp, |_| true).len(), 0);
        assert_eq!(blockers_of(&light, &live, cmp, |_| false).len(), 1);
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
            QueueOverrides::from([("a.json".to_owned(), 1)])
        );
        std::fs::write(dir.path().join(OVERRIDES_FILE), "[1]").unwrap();
        assert_eq!(read_overrides(dir.path()), QueueOverrides::new());
    }

    #[test]
    fn the_armada_priority_orders_before_the_class_unless_a_ticket_lacks_one() {
        let at = |pid, armada| Ticket {
            armada,
            ..ticket(pid, pid, Some(u32::from(pid == 1)))
        };
        let order = |tickets: [Ticket; 2]| {
            let overrides = QueueOverrides::new();
            let cmp = comparator_for(&tickets, &overrides);
            let mut sorted = tickets.to_vec();
            sorted.sort_by(|left, right| cmp.compare(left, right));
            sorted.iter().map(|item| item.pid).collect::<Vec<_>>()
        };

        assert_eq!(order([at(1, Some(1)), at(2, Some(2))]), [1, 2]);
        assert_eq!(order([at(1, Some(1)), at(2, None)]), [2, 1]);
    }

    #[rstest::rstest]
    #[case::closer_goes_first((Some(6), 0), (Some(2), 1_000), [2, 1])]
    #[case::a_long_wait_beats_closeness((Some(6), 0), (Some(2), 1_200_001), [1, 2])]
    #[case::an_old_ticket_turns_it_off((None, 0), (Some(2), 1_000), [1, 2])]
    fn closeness_breaks_ties_within_a_class(
        #[case] first: (Option<u32>, i64),
        #[case] second: (Option<u32>, i64),
        #[case] want: [i64; 2],
    ) {
        let at = |pid, (behind, queued): (Option<u32>, i64)| Ticket {
            armada: Some(2),
            behind,
            ..ticket(pid, queued, Some(0))
        };

        assert_eq!(
            order(&[at(1, first), at(2, second)], &QueueOverrides::new()),
            want
        );
    }
}
