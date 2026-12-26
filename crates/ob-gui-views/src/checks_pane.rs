use std::collections::BTreeMap;

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::checks::{
    Checks, Row as ChecksRow, SortValue as ChecksSort, Tone as ChecksTone,
    ViewName as ChecksViewName,
};
use ob_table::{
    CALL_KINDS, CHECK_KINDS, CallFilter, Cell, Column, FilterKind, Kind, SortState, duration_text,
    flip_direction, sort_rows, step_column,
};

use crate::call::{ActionCall, check_kill_call, check_move_call};
use crate::fetch::Fetch;
use crate::key::{ViewKey, plain};
use crate::lines::{Span, ViewLine, error_line, step};
use crate::slot::Slot;

const VIEWS: [(ChecksViewName, &str); 5] = [
    (ChecksViewName::Queue, "Queue"),
    (ChecksViewName::Runs, "Check runs"),
    (ChecksViewName::Bash, "Bash calls"),
    (ChecksViewName::Repl, "REPL calls"),
    (ChecksViewName::Tools, "Tool calls"),
];
const WINDOWS: [&str; 4] = ["1h", "24h", "7d", "all"];
const CELL_MAX: usize = 28;

macro_rules! value {
    ($at:literal) => {
        (stringify!($at), |row: &ChecksRow| value_at(row, $at))
    };
}

type Value = fn(&ChecksRow) -> Option<Cell>;

const VALUES: [(&str, Value); 8] = [
    value!(0),
    value!(1),
    value!(2),
    value!(3),
    value!(4),
    value!(5),
    value!(6),
    value!(7),
];

fn value_at(row: &ChecksRow, at: usize) -> Option<Cell> {
    row.sort.get(at)?.as_ref().map(|value| match value {
        ChecksSort::Number(figure) => Cell::Float(figure.get()),
        ChecksSort::Text(text) => Cell::Text(text.clone()),
    })
}

fn columns(model: &Checks) -> Vec<Column<ChecksRow>> {
    model
        .columns
        .iter()
        .zip(VALUES)
        .map(|(column, (id, value))| Column {
            id,
            label: "",
            kind: if column.numeric {
                Kind::Number
            } else {
                Kind::Text
            },
            starts_asc: column.starts_asc,
            value,
        })
        .collect()
}

const fn default_sort(view: ChecksViewName) -> Option<SortState> {
    let column = match view {
        ChecksViewName::Runs => "5",
        ChecksViewName::Bash | ChecksViewName::Repl => "3",
        ChecksViewName::Tools => "4",
        ChecksViewName::Queue | ChecksViewName::Unknown => return None,
    };

    Some(SortState { column, desc: true })
}

fn head(label: &str, sort: Option<SortState>) -> String {
    match sort {
        Some(sort) if sort.desc => format!("{label}▼"),
        Some(_) => format!("{label}▲"),
        None => label.to_owned(),
    }
}

fn waited_ms(row: &ChecksRow) -> Option<f64> {
    match value_at(row, 4) {
        Some(Cell::Float(ms)) => Some(ms),
        _ => None,
    }
}

fn kept(row: &ChecksRow, filter: CallFilter) -> bool {
    match filter.kind {
        FilterKind::All => true,
        FilterKind::Slow => row.ms.is_some_and(|ms| ms > filter.slow_ms),
        FilterKind::Failed => row.failed,
        FilterKind::Retried => row.retried,
        FilterKind::Large => row.chars.is_some_and(|chars| {
            chars.get() > f64::from(u32::try_from(filter.large_chars).unwrap_or(u32::MAX))
        }),
    }
}

#[derive(Debug)]
pub struct ChecksPane {
    slot: Slot<Checks>,
    view: ChecksViewName,
    window: Option<&'static str>,
    sorts: BTreeMap<&'static str, Option<SortState>>,
    filter: CallFilter,
    cursor: usize,
    selected: Option<String>,
    confirm: Option<String>,
    message: String,
    done: String,
    call: Option<ActionCall>,
    read: bool,
}

impl Default for ChecksPane {
    fn default() -> Self {
        Self {
            slot: Slot::default(),
            view: ChecksViewName::Queue,
            window: None,
            sorts: BTreeMap::new(),
            filter: CallFilter::default(),
            cursor: 0,
            selected: None,
            confirm: None,
            message: String::new(),
            done: String::new(),
            call: None,
            read: false,
        }
    }
}

impl ChecksPane {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn view_key(&self) -> ViewKey {
        let name = self.view.as_str();

        ViewKey::CheckViews(match self.window {
            Some(window) if self.view != ChecksViewName::Queue => format!("{name}/{window}"),
            _ => name.to_owned(),
        })
    }

    #[must_use]
    pub const fn shows_queue(&self) -> bool {
        matches!(self.view, ChecksViewName::Queue)
    }

    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        let key = self.view_key();
        let changed = self.slot.refresh(fetch, &key);

        if changed {
            self.follow();
        }

        changed
    }

    pub const fn take_call(&mut self) -> Option<ActionCall> {
        self.call.take()
    }

    pub const fn take_read(&mut self) -> bool {
        std::mem::replace(&mut self.read, false)
    }

    pub fn posted(&mut self, result: Result<(), String>) {
        let done = std::mem::take(&mut self.done);

        self.message = match result {
            Ok(()) => done,
            Err(why) => plain(&why),
        };
        self.read = true;
    }

    fn sort(&self) -> Option<SortState> {
        self.sorts
            .get(self.view.as_str())
            .copied()
            .unwrap_or_else(|| default_sort(self.view))
    }

    fn rows(&self) -> Vec<ChecksRow> {
        let Some(model) = self.slot.model() else {
            return Vec::new();
        };
        sort_rows(&model.rows, &columns(model), self.sort())
            .into_iter()
            .filter(|row| kept(row, self.filter))
            .collect()
    }

    fn follow(&mut self) {
        let rows = self.rows();

        if let Some(at) = self
            .selected
            .as_ref()
            .and_then(|key| rows.iter().position(|row| &row.key == key))
        {
            self.cursor = at;
        }
        self.settle(&rows);
    }

    fn settle(&mut self, rows: &[ChecksRow]) {
        self.cursor = self.cursor.min(rows.len().saturating_sub(1));
        self.selected = rows.get(self.cursor).map(|row| row.key.clone());
    }

    fn top(&mut self) {
        self.cursor = 0;
        let rows = self.rows();
        self.settle(&rows);
    }

    fn reset(&mut self) {
        self.slot = Slot::default();
        self.cursor = 0;
        self.selected = None;
        self.read = true;
    }

    fn next_view(&mut self) {
        let at = VIEWS
            .iter()
            .position(|(view, _)| *view == self.view)
            .map_or(0, |at| at.saturating_add(1));

        if let Some((view, _)) = VIEWS.get(at).or_else(|| VIEWS.first()) {
            self.view = *view;
        }
        self.filter.kind = FilterKind::All;
        self.reset();
    }

    fn next_window(&mut self) {
        let now = self.window.unwrap_or(if self.view == ChecksViewName::Runs {
            "24h"
        } else {
            "1h"
        });
        let at = WINDOWS
            .iter()
            .position(|window| *window == now)
            .map_or(0, |at| at.saturating_add(1));

        self.window = WINDOWS.get(at).or_else(|| WINDOWS.first()).copied();
        self.reset();
    }

    fn filter_key(&mut self, key: &str) {
        if key == "/" {
            let kinds = if self.view == ChecksViewName::Runs {
                CHECK_KINDS
            } else {
                CALL_KINDS
            };
            self.filter = self.filter.next_kind(kinds);
        } else if let Some(next) = self.filter.next_threshold() {
            self.filter = next;
        } else {
            "t sets the threshold of the slow and large filters".clone_into(&mut self.message);
        }
        self.top();
    }

    fn resort(&mut self, key: &str) {
        let Some(model) = self.slot.model() else {
            return;
        };
        let columns = columns(model);
        let next = match key {
            "S" => flip_direction(self.sort(), &columns),
            ">" | "]" => step_column(self.sort(), &columns, true),
            _ => step_column(self.sort(), &columns, false),
        };

        self.sorts.insert(self.view.as_str(), next);
        self.follow();
    }

    fn move_cursor(&mut self, key: &str) {
        let rows = self.rows();

        self.cursor = match key {
            "j" | "down" => step(self.cursor, 1, rows.len()),
            "k" | "up" => step(self.cursor, -1, rows.len()),
            "g" => 0,
            _ => rows.len().saturating_sub(1),
        };
        self.settle(&rows);
    }

    fn queue_key(&mut self, key: &str) -> bool {
        let way = match key {
            "d" => None,
            "K" => Some("up"),
            "J" => Some("down"),
            "T" => Some("top"),
            "B" => Some("bottom"),
            _ => return false,
        };
        let Some(row) = self.rows().get(self.cursor).cloned() else {
            return true;
        };

        match way {
            None => {
                self.message = format!(
                    "Kill {}? y to confirm, any other key cancels",
                    described(&row)
                );
                self.confirm = Some(row.key);
            }
            Some(_) if row.running => {
                "A running check has already started; only waiting checks move"
                    .clone_into(&mut self.message);
            }
            Some(_)
                if self
                    .sort()
                    .is_some_and(|sort| sort.column != "0" || sort.desc) =>
            {
                "Sort by # (queue order) to move checks".clone_into(&mut self.message);
            }
            Some(way) => {
                self.call = Some(check_move_call(&row.key, way));
            }
        }

        true
    }

    fn note_kill(&mut self, ticket: &str) {
        if let Some(row) = self.rows().iter().find(|row| row.key == ticket) {
            self.done = format!("Killed {}", described(row));
        }
    }

    fn press(&mut self, key: &str) -> bool {
        self.message.clear();

        if let Some(ticket) = self.confirm.take() {
            if key == "y" {
                self.note_kill(&ticket);
                self.call = Some(check_kill_call(&ticket));
            }

            return true;
        }
        let queue = self.shows_queue();

        match key {
            "j" | "down" | "k" | "up" | "g" | "G" => self.move_cursor(key),
            ">" | "]" | "<" | "[" | "S" => self.resort(key),
            "r" => self.read = true,
            "v" => self.next_view(),
            "w" if !queue => self.next_window(),
            "/" | "t" if !queue => self.filter_key(key),
            _ if queue => return self.queue_key(key),
            _ => return false,
        }

        true
    }

    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        let (mut pinned, listed) = self.parts();
        pinned.extend(listed);

        pinned
    }

    #[must_use]
    pub fn parts(&self) -> (Vec<ViewLine>, Vec<ViewLine>) {
        let mut out: Vec<ViewLine> = self.slot.error().map(error_line).into_iter().collect();

        out.push(tabs(self.view));
        let Some(model) = self.slot.model() else {
            if out.len() == 1 {
                out.push(ViewLine::plain("Reading\u{2026}", Token::InkMuted));
            }
            return (out, Vec::new());
        };
        let rows = self.rows();

        out.push(ViewLine::plain(self.status(model, &rows), Token::InkMuted));
        let message = if self.message.is_empty() {
            model.fault.as_deref().unwrap_or_default()
        } else {
            &self.message
        };
        out.push(ViewLine::plain(
            plain(message),
            if self.confirm.is_some() {
                Token::StatusAttention
            } else {
                Token::Ink
            },
        ));
        if rows.is_empty() {
            return (out, vec![ViewLine::plain(self.empty(), Token::InkMuted)]);
        }
        let widths = widths(model, &rows);
        let sort = self.sort();
        let heads = model
            .columns
            .iter()
            .zip(VALUES)
            .map(|(column, (id, _))| head(&column.label, sort.filter(|sort| sort.column == id)))
            .collect::<Vec<_>>();

        out.push(ViewLine::plain(laid(&heads, &widths), Token::InkMuted));
        let listed = rows
            .iter()
            .enumerate()
            .map(|(at, row)| ViewLine {
                spans: vec![Span::new(
                    plain(&laid(&row.cells, &widths)),
                    token(row.tone),
                )],
                selected: at == self.cursor,
            })
            .collect();

        (out, listed)
    }

    fn status(&self, model: &Checks, rows: &[ChecksRow]) -> String {
        if self.shows_queue() {
            let running = rows.iter().filter(|row| row.running).count();
            let counts = format!(
                "{running} running · {} waiting",
                rows.len().saturating_sub(running)
            );

            return match model.clear.as_ref() {
                Some(clear) => format!("{counts} · clear ~{clear}"),
                None => counts,
            };
        }
        let failed = rows.iter().filter(|row| row.failed).count();
        let ran = duration_text(rows.iter().filter_map(|row| row.ms).sum());
        let totals = if self.view == ChecksViewName::Runs {
            let waited: f64 = rows.iter().filter_map(waited_ms).sum();

            format!(
                "{} runs · {failed} not ok · ran {ran} · waited {}",
                rows.len(),
                duration_text(format!("{waited:.0}").parse().unwrap_or(0))
            )
        } else {
            format!("{} calls · {failed} failed · took {ran}", rows.len())
        };
        let note = self.filter.note();
        let span = match model.window.as_deref() {
            None | Some("all") => "All time".to_owned(),
            Some(window) => format!("Last {window}"),
        };
        let shown = format!("{span} · {} of {}", rows.len(), model.rows.len());

        if note.is_empty() {
            format!("{shown} · {totals}")
        } else {
            format!("{shown} · {note} · {totals}")
        }
    }

    fn empty(&self) -> String {
        let noun = match self.view {
            ChecksViewName::Queue => {
                return "No checks queued. `overbridge check <repo> -- <cmd>` queues one"
                    .to_owned();
            }
            ChecksViewName::Runs => "check runs",
            ChecksViewName::Bash => "Bash calls",
            ChecksViewName::Repl => "REPL calls",
            ChecksViewName::Tools | ChecksViewName::Unknown => "tool calls",
        };
        let note = self.filter.note();

        match (note.is_empty(), self.view) {
            (false, _) => format!("No {noun} match {note}"),
            (true, ChecksViewName::Runs) => "No checks finished in this window".to_owned(),
            (true, _) => format!("No {noun} in this window"),
        }
    }
}

fn described(row: &ChecksRow) -> String {
    let cell = |at: usize| row.cells.get(at).map_or("", String::as_str);

    plain(&format!("{}/{}: {}", cell(1), cell(2), cell(6)))
}

const fn token(tone: ChecksTone) -> Token {
    match tone {
        ChecksTone::Plain | ChecksTone::Unknown => Token::Ink,
        ChecksTone::Ok => Token::StatusDone,
        ChecksTone::Failed => Token::StatusFailed,
        ChecksTone::Running => Token::StatusRunning,
        ChecksTone::Warn => Token::StatusAttention,
        ChecksTone::Muted => Token::InkMuted,
    }
}

fn widths(model: &Checks, rows: &[ChecksRow]) -> Vec<usize> {
    model
        .columns
        .iter()
        .enumerate()
        .map(|(at, column)| {
            rows.iter()
                .filter_map(|row| row.cells.get(at))
                .map(|cell| cell.chars().count())
                .chain([column.label.chars().count().saturating_add(1)])
                .max()
                .unwrap_or(0)
                .min(CELL_MAX)
        })
        .collect()
}

fn laid(cells: &[String], widths: &[usize]) -> String {
    let last = cells.len().saturating_sub(1);

    cells
        .iter()
        .zip(widths)
        .enumerate()
        .map(|(at, (cell, width))| {
            if at == last {
                return cell.clone();
            }
            let cut: String = if cell.chars().count() > *width {
                cell.chars()
                    .take(width.saturating_sub(1))
                    .chain(['…'])
                    .collect()
            } else {
                cell.clone()
            };

            format!("{cut:<width$}")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn tabs(shown: ChecksViewName) -> ViewLine {
    ViewLine {
        spans: VIEWS
            .iter()
            .map(|(view, label)| {
                let token = if *view == shown {
                    Token::InkBright
                } else {
                    Token::InkMuted
                };

                Span::new(format!("{label}   "), token)
            })
            .collect(),
        selected: false,
    }
}

impl Pane<Vec<ViewLine>> for ChecksPane {
    fn title(&self) -> String {
        "checks".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        if self.press(&key_name(key)) {
            KeyOutcome::Consumed
        } else {
            KeyOutcome::Ignored
        }
    }

    fn view(&mut self) -> Vec<ViewLine> {
        self.lines()
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use crate::fetch::FetchError;

    use super::*;

    const QUEUE: &str = include_str!("../../../proto/fixtures/gui/gui-checks.queue.json");
    const RUNS: &str = include_str!("../../../proto/fixtures/gui/gui-checks.runs.json");

    struct Body(&'static str);

    impl Fetch for Body {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.to_owned())
        }
    }

    struct AllTime;

    impl Fetch for AllTime {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(RUNS.replace(r#""window": "24h""#, r#""window": "all""#))
        }
    }

    fn press(pane: &mut ChecksPane, keys: &[&str]) {
        for key in keys {
            pane.key(&Key {
                name: (*key).to_owned(),
                modifiers: Modifiers::NONE,
            });
        }
    }

    fn read(body: &'static str, keys: &[&str]) -> ChecksPane {
        let mut pane = ChecksPane::new();
        pane.refresh(&Body(body));
        press(&mut pane, keys);
        pane
    }

    fn runs(keys: &[&str]) -> ChecksPane {
        let mut pane = ChecksPane::new();
        press(&mut pane, &["v"]);
        pane.refresh(&Body(RUNS));
        press(&mut pane, keys);
        pane
    }

    fn selected(pane: &ChecksPane) -> String {
        pane.lines()
            .iter()
            .find(|line| line.selected)
            .map_or_default(ViewLine::text)
    }

    fn message(pane: &ChecksPane) -> String {
        pane.lines().get(2).map_or_default(ViewLine::text)
    }

    fn sent(pane: &mut ChecksPane) -> Option<(&'static str, serde_json::Value)> {
        pane.take_call()
            .map(|call| (call.action, serde_json::Value::Object(call.args)))
    }

    #[rstest]
    #[case::up("K", "up")]
    #[case::down("J", "down")]
    #[case::top("T", "top")]
    #[case::bottom("B", "bottom")]
    fn a_waiting_check_moves(#[case] key: &str, #[case] step: &str) {
        let mut pane = read(QUEUE, &["j", key]);

        assert_eq!(
            sent(&mut pane),
            Some((
                "check-move",
                serde_json::json!({"to": step, "id": "000000000002000-12.json"})
            ))
        );
    }

    #[rstest]
    #[case::running(&["K"], "A running check has already started; only waiting checks move")]
    #[case::sorted(&["j", ">", ">", "K"], "Sort by # (queue order) to move checks")]
    fn a_move_out_of_queue_order_is_refused(#[case] keys: &[&str], #[case] why: &str) {
        let mut pane = read(QUEUE, keys);

        assert_eq!((sent(&mut pane), message(&pane)), (None, why.to_owned()));
    }

    #[test]
    fn a_kill_runs_only_after_y() {
        let mut pane = read(QUEUE, &["j", "d"]);
        assert_eq!(
            message(&pane),
            "Kill dark-mode/api: cargo test -p api? y to confirm, any other key cancels"
        );
        assert_eq!(sent(&mut pane), None);

        press(&mut pane, &["n", "y"]);
        assert_eq!(sent(&mut pane), None);

        press(&mut pane, &["d", "y"]);
        assert_eq!(
            sent(&mut pane),
            Some((
                "check-kill",
                serde_json::json!({"id": "000000000002000-12.json"})
            ))
        );
        pane.posted(Ok(()));
        assert_eq!(message(&pane), "Killed dark-mode/api: cargo test -p api");
    }

    #[test]
    fn the_queue_status_counts_running_and_waiting_apart() {
        let pane = read(QUEUE, &[]);
        let status = pane.lines().get(1).map_or_default(ViewLine::text);

        assert!(status.starts_with("1 running · "), "{status}");
        assert!(status.contains(" waiting"), "{status}");
    }

    #[test]
    fn a_kill_prompt_is_pinned_apart_from_the_rows() {
        let pane = read(QUEUE, &["j", "d"]);
        let (pinned, listed) = pane.parts();

        assert!(pinned.iter().any(|line| line.text().starts_with("Kill ")));
        assert_eq!(pinned.iter().filter(|line| line.selected).count(), 0);
        assert_eq!(listed.iter().position(|line| line.selected), Some(1));
    }

    #[test]
    fn the_all_window_reads_as_all_time() {
        let mut pane = ChecksPane::new();
        press(&mut pane, &["v"]);
        pane.refresh(&AllTime);
        let status = pane.lines().get(1).map_or_default(ViewLine::text);

        assert!(status.starts_with("All time · 2 of 2"), "{status}");
    }

    #[test]
    fn runs_open_slowest_first_and_filter_to_the_failed() {
        let pane = runs(&[]);
        assert!(selected(&pane).contains("cargo test -p api"));

        let pane = runs(&["/", "/"]);
        assert_eq!(
            pane.lines().get(1).map(ViewLine::text),
            Some(
                "Last 24h · 1 of 2 · failed · 1 runs · 1 not ok · ran 1m35s · waited 4s".to_owned()
            )
        );
    }

    #[test]
    fn the_cursor_stays_on_its_row_across_a_sort_and_a_read() {
        let mut pane = runs(&["j", "S"]);
        assert!(selected(&pane).contains("nx test web"));

        pane.refresh(&Body(RUNS));
        assert!(selected(&pane).contains("nx test web"));
    }

    #[rstest]
    #[case::view(&["v"], "/view/checks/runs")]
    #[case::window(&["v", "w"], "/view/checks/runs/7d")]
    #[case::kept_across_views(&["v", "w", "v"], "/view/checks/bash/7d")]
    #[case::queue_has_none(&["v", "w", "v", "v", "v", "v"], "/view/checks/queue")]
    fn a_key_chooses_what_is_read(#[case] keys: &[&str], #[case] path: &str) {
        let mut pane = ChecksPane::new();
        press(&mut pane, keys);

        assert_eq!(
            (pane.view_key().path(), pane.take_read()),
            (path.to_owned(), true)
        );
    }
}
