use std::collections::HashSet;
use std::path::Path;

use ob_checkq::predict::Predictor;
use ob_checkq::ticket::{
    QueueOverrides, Ticket, comparator_for, file_name, read_overrides, read_tickets, split_queue,
};
use ob_proto::gui::check_queue::{CheckQueue, QueuedCheck};
use ob_shellview::redact_command;
use ob_termtext::strip_control;

use crate::moves::Move;
use crate::queue::{CheckRow, check_rows, moved_overrides, queue_estimates};

#[derive(Debug, Default)]
pub struct LiveQueue {
    pub rows: Vec<CheckRow>,
    pub overrides: QueueOverrides,
}

#[must_use]
pub fn ticket_pids(dir: &Path) -> Vec<i64> {
    read_tickets(dir, &QueueOverrides::new())
        .iter()
        .map(|ticket| ticket.pid)
        .collect()
}

#[must_use]
pub fn live_queue<S: std::hash::BuildHasher>(
    meta: &Path,
    dir: &Path,
    alive: &HashSet<i64, S>,
    now_ms: i64,
) -> LiveQueue {
    let overrides = read_overrides(dir);
    let (live, _) = split_queue(read_tickets(dir, &overrides), |pid| alive.contains(&pid));

    queue_of(live, overrides, &Predictor::read(meta), now_ms)
}

fn queue_of(
    mut live: Vec<Ticket>,
    overrides: QueueOverrides,
    predictor: &Predictor,
    now_ms: i64,
) -> LiveQueue {
    let cmp = comparator_for(&live, &overrides);
    live.sort_by(|left, right| cmp.compare(left, right));
    let (running, waiting): (Vec<Ticket>, Vec<Ticket>) =
        live.into_iter().partition(Ticket::is_running);
    let estimates = queue_estimates(&running, &waiting, predictor, now_ms, None);

    LiveQueue {
        rows: check_rows(&running, &waiting, &overrides, &estimates),
        overrides,
    }
}

#[must_use]
pub fn queue_model(rows: &[CheckRow], now_ms: i64) -> CheckQueue {
    let checks = rows
        .iter()
        .map(|row| {
            let ticket = &row.ticket;
            let since = if row.running {
                ticket.running_since_ms.unwrap_or(now_ms)
            } else {
                ticket.queued_at_ms
            };

            QueuedCheck {
                id: file_name(ticket),
                running: row.running,
                check: strip_control(&redact_command(&ticket.command)),
                repo: strip_control(&ticket.repo),
                ws: strip_control(&ticket.ws),
                elapsed_ms: u64::try_from(now_ms.saturating_sub(since)).unwrap_or(0),
                // this model has no mark for a borrowed estimate, so it carries only the command's own
                estimate_ms: row
                    .eta
                    .filter(|eta| !eta.similar)
                    .and_then(|eta| eta.run_ms),
            }
        })
        .collect();

    CheckQueue { checks }
}

#[must_use]
pub fn moved_by_id(queue: &LiveQueue, id: &str, step: Move) -> Option<QueueOverrides> {
    if queue.rows.iter().any(|row| row.ticket.rank.is_none()) {
        return None;
    }
    let at = queue
        .rows
        .iter()
        .position(|row| file_name(&row.ticket) == id)?;

    moved_overrides(&queue.rows, at, step, &queue.overrides)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const NOW: i64 = 100_000;

    fn ticket(pid: i64, queued_at_ms: i64, run_pid: Option<i64>) -> Ticket {
        Ticket {
            pid,
            ws: "ws".to_owned(),
            repo: "app".to_owned(),
            command: format!("check {pid}"),
            queued_at_ms,
            priority: None,
            rank: Some(0),
            icon: None,
            heavy: None,
            peak_bytes: None,
            run_pid,
            running_since_ms: run_pid.map(|_| 40_000),
            hold: None,
            lane: None,
            requeued_at_ms: None,
            armada: None,
            behind: None,
            kind: None,
        }
    }

    fn queue() -> LiveQueue {
        let live = vec![
            ticket(1, 10_000, Some(11)),
            ticket(2, 20_000, None),
            ticket(3, 30_000, None),
        ];

        queue_of(live, QueueOverrides::new(), &Predictor::default(), NOW)
    }

    #[test]
    fn elapsed_counts_from_the_start_when_running_and_the_queueing_when_waiting() {
        let model = queue_model(&queue().rows, NOW);
        let seen: Vec<(&str, bool, u64)> = model
            .checks
            .iter()
            .map(|check| (check.check.as_str(), check.running, check.elapsed_ms))
            .collect();

        assert_eq!(
            seen,
            [
                ("check 1", true, 60_000),
                ("check 2", false, 80_000),
                ("check 3", false, 70_000),
            ]
        );
    }

    #[rstest]
    #[case::up("000000000030000-3.json", Move::Up, Some([30_000, 20_000]))]
    #[case::top_already("000000000020000-2.json", Move::Top, None)]
    #[case::running("000000000010000-1.json", Move::Bottom, None)]
    #[case::unknown("000000000090000-9.json", Move::Up, None)]
    fn a_move_swaps_keys_of_waiting_checks_only(
        #[case] id: &str,
        #[case] step: Move,
        #[case] want: Option<[i64; 2]>,
    ) {
        let keys = moved_by_id(&queue(), id, step).map(|out| {
            ["000000000020000-2.json", "000000000030000-3.json"]
                .map(|name| out.get(name).copied().unwrap_or_default())
        });

        assert_eq!(keys, want);
    }

    #[test]
    fn live_checks_are_ordered_by_rank_over_the_time_order_they_were_read_in() {
        let live = vec![
            Ticket {
                rank: Some(1),
                ..ticket(1, 10_000, None)
            },
            ticket(2, 20_000, None),
        ];

        let rows = queue_of(live, QueueOverrides::new(), &Predictor::default(), NOW).rows;

        let pids: Vec<i64> = rows.iter().map(|row| row.ticket.pid).collect();
        assert_eq!(pids, [2, 1]);
    }

    #[test]
    fn no_move_is_offered_while_an_unranked_check_keeps_the_queue_in_time_order() {
        let live = vec![
            Ticket {
                rank: None,
                ..ticket(1, 10_000, None)
            },
            ticket(2, 20_000, None),
        ];
        let queue = queue_of(live, QueueOverrides::new(), &Predictor::default(), NOW);

        let moved = moved_by_id(&queue, "000000000020000-2.json", Move::Up);

        assert_eq!(moved, None);
    }
}
