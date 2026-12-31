//! The check queue view.

use std::collections::{BTreeMap, BTreeSet};

use ob_checkq::estimate::{
    Eta, Store, eta_slots, format_duration, format_elapsed, last_done_ms, queue_etas_with,
    recorded_for, store_key,
};
use ob_checkq::predict::{Prediction, Predictor};
use ob_checkq::ticket::{QueueOverrides, Ticket, file_name, sort_key};
use ob_shellview::redact_command;
use ob_table::{Cell, Column, Kind, SortState, mark_cell, sort_title};
use ob_termtext::{
    Color, bold, box_bottom, box_row, box_top, cell, colorize, dim, fit, inverse, strip_control,
};

use crate::CHECKS_CHROME;
use crate::moves::{Move, moved_index, spread_keys};
use crate::text::{column, icon_cell};

const EMPTY: &str = "no checks queued. `overbridge check <repo> -- <cmd>` queues one";
const LEGEND: &str = "j/k select   g/G ends   </> column   d kill   v view   S asc/desc   r refresh   q quit   K/J T/B reorder";

const ICON_COLUMNS: usize = 2;
const WS_COLUMNS: usize = 24;
const REPO_COLUMNS: usize = 14;
const STATE_COLUMNS: usize = 9;
const EST_COLUMNS: usize = 7;
const ETA_COLUMNS: usize = 13;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRow {
    pub ticket: Ticket,
    /// Sort key under the current overrides.
    pub key: i64,
    pub running: bool,
    /// Position in queue order: running first, then the waiting in start order.
    pub order: usize,
    /// Expected start and finish, from past run times.
    pub eta: Option<Eta>,
}

/// Each ticket's ETA by file name, and when the queue should be empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueueEstimates {
    pub etas: BTreeMap<String, Eta>,
    pub clear_ms: Option<u64>,
}

/// The middle of the usual run times of `repo`'s commands.
fn typical_run_ms(store: &Store, repo: &str) -> Option<u64> {
    let prefix = store_key(repo, "");
    let mut usual: Vec<u64> = store
        .keys()
        .filter_map(|key| key.strip_prefix(&prefix))
        .filter_map(|command| recorded_for(store, repo, command))
        .map(|past| past.run_ms)
        .collect();
    usual.sort_unstable();

    usual.get(usual.len() / 2).copied()
}

/// `max_parallel` caps the lanes when known. A row's ETA uses its own or a similar command's past
/// runs; `clear_ms` also guesses the commands with neither.
#[must_use]
pub fn queue_estimates(
    running: &[Ticket],
    waiting: &[Ticket],
    predictor: &Predictor,
    now_ms: i64,
    max_parallel: Option<usize>,
) -> QueueEstimates {
    let live: Vec<Ticket> = running.iter().chain(waiting).cloned().collect();
    let slots = eta_slots(running.len(), max_parallel);
    let own_run = |ticket: &Ticket| {
        let command = redact_command(&ticket.command);

        if ticket.is_running() {
            predictor.predict_running(&ticket.repo, &command)
        } else {
            predictor.predict(&ticket.repo, &command)
        }
    };
    let guessed_run = |ticket: &Ticket| {
        own_run(ticket).or_else(|| {
            typical_run_ms(predictor.runs(), &ticket.repo).map(|run_ms| Prediction {
                run_ms,
                similar: true,
            })
        })
    };
    let etas = queue_etas_with(&live, slots, now_ms, &own_run);
    let done: Vec<Option<u64>> = queue_etas_with(&live, slots, now_ms, &guessed_run)
        .values()
        .map(|eta| eta.done_ms)
        .collect();

    QueueEstimates {
        clear_ms: last_done_ms(&done),
        etas,
    }
}

/// Running first, then waiting in start order; both lists must already be in queue order.
#[must_use]
pub fn check_rows(
    running: &[Ticket],
    waiting: &[Ticket],
    overrides: &QueueOverrides,
    estimates: &QueueEstimates,
) -> Vec<CheckRow> {
    // the keys of a queue that orders by class only, as `comparator_for` picks
    let by_class = running
        .iter()
        .chain(waiting)
        .any(|ticket| ticket.armada.is_none());
    let unplaced = running
        .iter()
        .chain(waiting)
        .any(|ticket| ticket.behind.is_none());
    let key = move |ticket: &Ticket| {
        let plain = Ticket {
            armada: ticket.armada.filter(|_| !by_class),
            behind: ticket.behind.filter(|_| !by_class && !unplaced),
            ..ticket.clone()
        };

        sort_key(&plain, overrides)
    };

    running
        .iter()
        .map(|ticket| (ticket, true))
        .chain(waiting.iter().map(|ticket| (ticket, false)))
        .enumerate()
        .map(|(order, (ticket, running))| CheckRow {
            key: key(ticket),
            running,
            order,
            eta: estimates.etas.get(&file_name(ticket)).copied(),
            ticket: ticket.clone(),
        })
        .collect()
}

fn ms_cell(ms: u64) -> Option<Cell> {
    i64::try_from(ms).ok().map(Cell::Number)
}

fn whole(count: usize) -> Option<Cell> {
    i64::try_from(count).ok().map(Cell::Number)
}

fn eta_ms(row: &CheckRow) -> Option<u64> {
    let eta = row.eta?;

    if row.running {
        eta.done_ms
    } else {
        eta.start_ms
    }
}

/// `state` sorts by time running or waiting; `est` and `eta` come from the estimates.
#[must_use]
pub fn queue_columns() -> [Column<CheckRow>; 7] {
    [
        Column {
            id: "queue",
            label: "#",
            kind: Kind::Number,
            starts_asc: true,
            value: |row| whole(row.order),
        },
        Column {
            id: "workspace",
            label: "workspace",
            kind: Kind::Text,
            starts_asc: false,
            value: |row| Some(Cell::Text(row.ticket.ws.clone())),
        },
        Column {
            id: "repo",
            label: "repo",
            kind: Kind::Text,
            starts_asc: false,
            value: |row| Some(Cell::Text(row.ticket.repo.clone())),
        },
        Column {
            id: "state",
            label: "state",
            kind: Kind::Number,
            starts_asc: false,
            value: |row| {
                let since = if row.running {
                    row.ticket
                        .running_since_ms
                        .unwrap_or(row.ticket.queued_at_ms)
                } else {
                    row.ticket.queued_at_ms
                };

                Some(Cell::Number(since.saturating_neg()))
            },
        },
        Column {
            id: "est",
            label: "est",
            kind: Kind::Number,
            starts_asc: false,
            value: |row| row.eta.and_then(|eta| eta.run_ms).and_then(ms_cell),
        },
        Column {
            id: "eta",
            label: "eta",
            kind: Kind::Number,
            starts_asc: true,
            value: |row| eta_ms(row).and_then(ms_cell),
        },
        Column {
            id: "command",
            label: "command",
            kind: Kind::Text,
            starts_asc: false,
            value: |row| Some(Cell::Text(row.ticket.command.clone())),
        },
    ]
}

/// True when `sort` shows run order, so a check can be moved.
#[must_use]
pub fn is_queue_order(sort: Option<SortState>) -> bool {
    sort.is_none_or(|state| state.column == "queue" && !state.desc)
}

/// The overrides after moving `rows[selected]`: waiting checks take the same keys in the new order,
/// so no key is needed between two others. None when the check is running or already there.
#[must_use]
pub fn moved_overrides(
    rows: &[CheckRow],
    selected: usize,
    step: Move,
    overrides: &QueueOverrides,
) -> Option<QueueOverrides> {
    let chosen = rows.get(selected).filter(|row| !row.running)?;
    let waiting: Vec<&CheckRow> = rows.iter().filter(|row| !row.running).collect();
    let from = waiting.iter().position(|row| std::ptr::eq(*row, chosen))?;
    let to = moved_index(waiting.len(), from, step)?;

    let mut reordered = waiting.clone();
    reordered.remove(from);
    reordered.insert(to, chosen);

    let keys = spread_keys(&waiting.iter().map(|row| row.key).collect::<Vec<_>>());
    let live: BTreeSet<String> = rows.iter().map(|row| file_name(&row.ticket)).collect();
    let mut out: QueueOverrides = overrides
        .iter()
        .filter(|(name, _)| live.contains(*name))
        .map(|(name, key)| (name.clone(), *key))
        .collect();

    for (at, row) in reordered.iter().enumerate() {
        out.insert(
            file_name(&row.ticket),
            keys.get(at).copied().unwrap_or(row.key),
        );
    }

    Some(out)
}

#[derive(Debug, Clone, Default)]
pub struct ChecksView<'a> {
    /// The window's label for the title, "24h" when absent.
    pub window_label: Option<&'a str>,
    /// The active filter's words ("slow > 1m"); empty for none.
    pub filter_note: &'a str,
    /// Runs before the filter, for "shown of total".
    pub total: Option<usize>,
    pub selected: usize,
    pub offset: usize,
    pub height: usize,
    pub width: usize,
    pub message: &'a str,
    pub now: i64,
    /// Marked in the header.
    pub sort: Option<SortState>,
}

/// `~3m05s`, `?3m05s` when it is taken from similar commands, or `?` alone when nothing like the
/// command has finished in its repo.
fn est_text(eta: Option<Eta>) -> String {
    eta.and_then(|eta| Some((eta.run_ms?, eta.similar)))
        .map_or_else(
            || "?".to_owned(),
            |(ms, similar)| {
                // one mark either way, so the column keeps its width
                let mark = if similar { "?" } else { "~" };
                format!("{mark}{}", format_duration(ms))
            },
        )
}

/// A running check's time left, or a waiting one's start; blank when it cannot be known.
fn eta_text(row: &CheckRow) -> String {
    let eta = row.eta;

    if row.running {
        return match eta.and_then(|eta| eta.done_ms) {
            None => String::new(),
            Some(ms) if ms > 0 => format!("done ~{}", format_duration(ms)),
            Some(_) => "overdue".to_owned(),
        };
    }

    eta.and_then(|eta| eta.start_ms)
        .map_or_else(String::new, |ms| format!("start ~{}", format_duration(ms)))
}

fn ago(now: i64, then: i64) -> String {
    format_elapsed(now.saturating_sub(then))
}

pub(crate) fn queue_cells(row: &CheckRow, now: i64) -> [String; 7] {
    let ticket = &row.ticket;
    let state = if row.running {
        format!("▶ {}", ago(now, ticket.running_since_ms.unwrap_or(now)))
    } else {
        format!("⧗ {}", ago(now, ticket.queued_at_ms))
    };

    [
        strip_control(class_icon(ticket).unwrap_or("")),
        strip_control(&ticket.ws),
        strip_control(&ticket.repo),
        state,
        est_text(row.eta),
        eta_text(row),
        strip_control(&ticket.command),
    ]
}

fn row_text(row: &CheckRow, now: i64) -> String {
    let [_, _, _, state, est, eta, command] = queue_cells(row, now);
    let ticket = &row.ticket;

    format!(
        "{} {} {} {} {} {} {command}",
        icon_cell(class_icon(ticket), ICON_COLUMNS),
        column(&ticket.ws, WS_COLUMNS),
        column(&ticket.repo, REPO_COLUMNS),
        cell(&state, STATE_COLUMNS),
        cell(&est, EST_COLUMNS),
        cell(&eta, ETA_COLUMNS),
    )
}

/// The ticket's class icon; a heavy one with none still gets a mark to colour.
fn class_icon(ticket: &Ticket) -> Option<&str> {
    ticket
        .icon
        .as_deref()
        .filter(|icon| !icon.is_empty())
        .or_else(|| ticket.is_heavy().then_some("●"))
}

/// A running row is blue; a heavy check's class icon is purple, running or not.
fn paint_row(text: &str, row: &CheckRow) -> String {
    let base = |part: &str| {
        if row.running {
            colorize(part, Color::Blue)
        } else {
            part.to_owned()
        }
    };
    if !row.ticket.is_heavy() {
        return base(text);
    }

    // the icon is the row's first word
    let (icon, rest) = text.split_at(text.find(' ').unwrap_or(text.len()));

    format!("{}{}", colorize(icon, Color::Purple), base(rest))
}

/// The bottom border's estimate of when the queue empties.
fn queue_done_text(estimates: &QueueEstimates) -> String {
    estimates
        .clear_ms
        .filter(|ms| *ms > 0)
        .map_or_else(String::new, |ms| {
            format!(" · clear ~{}", format_duration(ms))
        })
}

/// An error in red, another message in bold, else the keys.
pub(crate) fn footer(message: &str, legend: &str, inner: usize) -> String {
    if message.starts_with("error: ") {
        colorize(&fit(message, inner), Color::Red)
    } else if message.is_empty() {
        dim(&fit(legend, inner))
    } else {
        bold(&fit(message, inner))
    }
}

/// `rows` must already be in screen order.
#[must_use]
pub fn render_checks(
    rows: &[CheckRow],
    view: &ChecksView<'_>,
    estimates: &QueueEstimates,
) -> Vec<String> {
    let inner = view.width.saturating_sub(4);
    let body = view.height.saturating_sub(CHECKS_CHROME).max(1);
    let sort = view.sort;
    let mark = |label: &str, width: usize, id: &str| {
        mark_cell(&cell(label, width), label, sort, id, false)
    };
    let head = [
        mark("#", ICON_COLUMNS, "queue"),
        mark("workspace", WS_COLUMNS, "workspace"),
        mark("repo", REPO_COLUMNS, "repo"),
        mark("state", STATE_COLUMNS, "state"),
        mark("est", EST_COLUMNS, "est"),
        mark("eta", ETA_COLUMNS, "eta"),
        mark_cell("command", "command", sort, "command", true),
    ]
    .join(" ");

    let visible: Vec<&CheckRow> = rows.iter().skip(view.offset).take(body).collect();
    let mut lines: Vec<String> = visible
        .iter()
        .enumerate()
        .map(|(at, row)| {
            let text = fit(&row_text(row, view.now), inner);

            box_row(&if view.offset.saturating_add(at) == view.selected {
                inverse(&text)
            } else {
                paint_row(&text, row)
            })
        })
        .collect();

    for at in 0..body.saturating_sub(visible.len()) {
        lines.push(box_row(&if rows.is_empty() && at == 0 {
            dim(&fit(EMPTY, inner))
        } else {
            fit("", inner)
        }));
    }

    let running = rows.iter().filter(|row| row.running).count();
    let columns = queue_columns();
    let title = format!(
        "Check queue{}",
        sort.map_or_else(String::new, |_| format!(
            " · {}",
            sort_title(sort, &columns)
        ))
    );
    let mut out = vec![
        box_top(&title, view.width),
        box_row(&dim(&fit(&head, inner))),
    ];

    out.extend(lines);
    out.push(box_row(&footer(view.message, LEGEND, inner)));
    out.push(box_bottom(
        view.width,
        &format!(
            "{running} running · {} waiting{}",
            rows.len().saturating_sub(running),
            queue_done_text(estimates)
        ),
        Color::Blue,
    ));

    out
}

#[cfg(test)]
mod tests {
    use ob_checkq::predict::Predictor;
    use ob_checkq::ticket::Ticket;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::collections::BTreeMap;

    use super::{CheckRow, class_icon, paint_row, queue_estimates};

    fn waiting(repo: &str, command: &str) -> Ticket {
        Ticket {
            pid: 1,
            ws: "ws".to_owned(),
            repo: repo.to_owned(),
            command: command.to_owned(),
            queued_at_ms: 0,
            priority: None,
            rank: None,
            icon: None,
            heavy: None,
            peak_bytes: None,
            run_pid: None,
            running_since_ms: None,
            hold: None,
            lane: None,
            requeued_at_ms: None,
            armada: None,
            behind: None,
            kind: None,
        }
    }

    #[rstest]
    #[case::known("app", "build", Some(60_000))]
    #[case::new_command_takes_the_repo_middle("app", "test new", Some(60_000))]
    #[case::repo_never_run("lib", "build", None)]
    #[case::too_long_to_key("app", &"x".repeat(600), Some(60_000))]
    fn the_queue_clears_by_a_guess_for_a_new_command(
        #[case] repo: &str,
        #[case] command: &str,
        #[case] expected: Option<u64>,
    ) {
        let store = [
            ("cmd app build", 60_000),
            ("cmd app lint", 5_000),
            ("cmd app e2e", 600_000),
        ]
        .map(|(key, ms)| (key.to_owned(), vec![ms]))
        .into();

        let estimates = queue_estimates(
            &[],
            &[waiting(repo, command)],
            &Predictor::new(store, BTreeMap::new(), None),
            0,
            None,
        );

        assert_eq!(estimates.clear_ms, expected);
    }

    #[rstest]
    #[case::light_waiting(false, false, "i ws")]
    #[case::light_running(false, true, "\x1b[34mi ws\x1b[0m")]
    #[case::heavy_waiting(true, false, "\x1b[35mi\x1b[0m ws")]
    #[case::heavy_running(true, true, "\x1b[35mi\x1b[0m\x1b[34m ws\x1b[0m")]
    fn only_a_heavy_icon_is_purple(
        #[case] heavy: bool,
        #[case] running: bool,
        #[case] expected: &str,
    ) {
        let row = CheckRow {
            ticket: Ticket {
                pid: 1,
                ws: "ws".to_owned(),
                repo: String::new(),
                command: String::new(),
                queued_at_ms: 0,
                priority: None,
                rank: None,
                icon: None,
                heavy: Some(heavy),
                peak_bytes: None,
                run_pid: None,
                running_since_ms: None,
                hold: None,
                lane: None,
                requeued_at_ms: None,
                armada: None,
                behind: None,
                kind: None,
            },
            key: 0,
            running,
            order: 0,
            eta: None,
        };

        assert_eq!(paint_row("i ws", &row), expected);
        assert_eq!(class_icon(&row.ticket), heavy.then_some("●"));
    }
}
