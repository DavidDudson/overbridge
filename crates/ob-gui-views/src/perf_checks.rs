use ob_gui_api::{Key, KeyOutcome, Token, key_name};
use ob_proto::gui::check_queue::{CheckQueue, QueuedCheck};
use ob_proto::gui::perf::{PerfChip, PerfMarks};
use serde_json::Value as Json;

use crate::call::ActionCall;
use crate::fetch::Fetch;
use crate::key::ViewKey;
use crate::lines::{ViewLine, error_line};
use crate::perf_narrow::{NO_MATCH, Narrow, PROBLEM};
use crate::slot::Slot;
use crate::table::{Cell, Column, Kind, Row, Table, TableState, Value};

const CHECK_MOVE: &str = "check-move";
const CHECK_KILL: &str = "check-kill";

const COLUMNS: [Column; 6] = [
    Column {
        title: "Order",
        kind: Kind::Number,
    },
    Column {
        title: "State",
        kind: Kind::Text,
    },
    Column {
        title: "Check",
        kind: Kind::Text,
    },
    Column {
        title: "Workspace",
        kind: Kind::Text,
    },
    Column {
        title: "Elapsed",
        kind: Kind::Number,
    },
    Column {
        title: "Estimate",
        kind: Kind::Number,
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedCheck {
    pub title: String,
    pub state: String,
    pub movable: bool,
    pub asking: bool,
}

#[derive(Debug, Default)]
pub struct PerfChecks {
    queue: Slot<CheckQueue>,
    table: TableState,
    selected: Option<String>,
    asking: Option<String>,
    call: Option<ActionCall>,
    failed: Option<String>,
    pub(crate) narrow: Narrow,
}

fn duration(ms: u64) -> String {
    let secs = ms / 1000;
    match (secs / 3600, secs / 60 % 60, secs % 60) {
        (0, 0, secs) => format!("{secs}s"),
        (0, mins, secs) => format!("{mins}m{secs:02}s"),
        (hours, mins, _) => format!("{hours}h{mins:02}m"),
    }
}

fn text(value: &str, token: Token) -> Cell {
    Cell {
        value: Some(Value::Text(value.to_owned())),
        text: value.to_owned(),
        token,
    }
}

fn time(ms: Option<u64>) -> Cell {
    Cell {
        value: ms.map(Value::Number),
        text: ms.map_or_else(|| "?".to_owned(), duration),
        token: Token::InkMuted,
    }
}

fn row(order: u64, check: &QueuedCheck) -> Row {
    let (state, token) = if check.running {
        ("Running", Token::StatusRunning)
    } else {
        ("Waiting", Token::InkMuted)
    };

    Row {
        id: check.id.clone(),
        cells: vec![
            Cell {
                value: Some(Value::Number(order)),
                text: order.to_string(),
                token: Token::InkMuted,
            },
            text(state, token),
            text(&check.check, Token::Ink),
            text(&check.ws, Token::Ink),
            time(Some(check.elapsed_ms)),
            time(check.estimate_ms),
        ],
    }
}

impl PerfChecks {
    /// Queued and running.
    #[must_use]
    pub fn total(&self) -> usize {
        self.checks().len()
    }

    pub fn refresh(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool {
        let changed = self.queue.refresh(fetch, key);
        if self
            .asking
            .as_deref()
            .is_some_and(|id| self.find(id).is_none())
        {
            self.asking = None;
        }

        changed
    }

    fn checks(&self) -> &[QueuedCheck] {
        self.queue
            .model()
            .map_or(&[], |queue| queue.checks.as_slice())
    }

    fn find(&self, id: &str) -> Option<&QueuedCheck> {
        self.checks().iter().find(|check| check.id == id)
    }

    #[must_use]
    pub fn table(&self) -> Option<Table> {
        let rows = self.narrow.apply(self.rows(), true);
        let columns: Vec<Column> = COLUMNS.into_iter().chain([PROBLEM]).collect();

        (!rows.is_empty()).then(|| self.table.table(&columns, rows))
    }

    /// The check, unless the filter hides it: no key acts on a row out of sight.
    fn in_sight(&self, id: &str) -> Option<&QueuedCheck> {
        self.find(id).filter(|_| {
            self.narrow
                .apply(self.rows(), false)
                .iter()
                .any(|row| row.id == id)
        })
    }

    /// Each queued check in queue order, with the chip its state matches.
    pub(crate) fn rows(&self) -> Vec<(Row, PerfMarks)> {
        (1..)
            .zip(self.checks())
            .map(|(order, check)| {
                let chip = if check.running {
                    PerfChip::Running
                } else {
                    PerfChip::Waiting
                };
                let late = check.running
                    && check
                        .estimate_ms
                        .is_some_and(|estimate| check.elapsed_ms > estimate);
                let marks = PerfMarks {
                    problem: late.then(|| "Past its estimate".to_owned()),
                    chips: vec![chip],
                };

                (row(order, check), marks)
            })
            .collect()
    }

    #[must_use]
    pub fn notes(&self) -> Vec<ViewLine> {
        let mut out: Vec<ViewLine> = self
            .queue
            .error()
            .into_iter()
            .chain(self.failed.as_deref())
            .map(error_line)
            .collect();
        let Some(queue) = self.queue.model() else {
            return out;
        };
        let running = queue.checks.iter().filter(|check| check.running).count();
        let summary = if queue.checks.is_empty() {
            "No checks queued".to_owned()
        } else {
            format!(
                "{running} running, {} waiting",
                queue.checks.len().saturating_sub(running)
            )
        };
        out.push(ViewLine::plain(summary, Token::InkMuted));
        if !queue.checks.is_empty() && self.table().is_none() {
            out.push(ViewLine::plain(NO_MATCH, Token::InkMuted));
        }

        out
    }

    #[must_use]
    pub fn picked(&self) -> Option<PickedCheck> {
        let id = self.asking.as_deref().or(self.selected.as_deref())?;
        let check = self.in_sight(id)?;
        let state = if check.running {
            format!("Running for {}", duration(check.elapsed_ms))
        } else {
            check.estimate_ms.map_or_else(
                || "Waiting".to_owned(),
                |ms| format!("Waiting, about {} once it starts", duration(ms)),
            )
        };

        Some(PickedCheck {
            title: format!("{} for {}", check.check, check.ws),
            state,
            movable: !check.running && self.in_queue_order(),
            asking: self.asking.is_some(),
        })
    }

    pub fn select(&mut self, id: &str) {
        self.table.select(id);
        self.selected = Some(id.to_owned());
        self.asking = None;
    }

    pub fn sort_by(&mut self, column: usize) {
        self.table.sort_by(&COLUMNS, column);
    }

    pub const fn take_call(&mut self) -> Option<ActionCall> {
        self.call.take()
    }

    pub fn posted(&mut self, result: Result<(), String>) {
        self.failed = result.err();
    }

    fn post(&mut self, action: &'static str, args: &[(&str, &str)]) {
        self.failed = None;
        self.call = Some(ActionCall {
            action,
            args: args
                .iter()
                .map(|(key, value)| ((*key).to_owned(), Json::from(*value)))
                .collect(),
        });
    }

    fn in_queue_order(&self) -> bool {
        !self.narrow.is_on()
            && self
                .table
                .sort()
                .is_none_or(|sort| sort.column == 0 && !sort.descending)
    }

    fn move_picked(&mut self, to: &str) {
        let Some(id) = self
            .selected
            .clone()
            .filter(|id| self.in_sight(id).is_some())
        else {
            return;
        };
        if !self.in_queue_order() {
            self.failed = Some("Clear filters and sort by Order to move a check".to_owned());
        } else if self.find(&id).is_some_and(|check| !check.running) {
            self.post(CHECK_MOVE, &[("id", &id), ("to", to)]);
        }
    }

    pub fn key(&mut self, key: &Key) -> KeyOutcome {
        let name = key_name(key);
        if let Some(id) = self.asking.clone() {
            match name.as_str() {
                "y" => {
                    self.asking = None;
                    self.post(CHECK_KILL, &[("id", &id)]);
                }
                "n" | "escape" => self.asking = None,
                _ => {}
            }

            return KeyOutcome::Consumed;
        }
        match name.as_str() {
            "K" => self.move_picked("up"),
            "J" => self.move_picked("down"),
            "T" => self.move_picked("top"),
            "B" => self.move_picked("bottom"),
            "d" => {
                self.asking = self
                    .selected
                    .clone()
                    .filter(|id| self.in_sight(id).is_some());
            }
            _ => {
                let Some(shown) = self.table() else {
                    return KeyOutcome::Ignored;
                };
                let outcome = self.table.key(key, &shown);
                if let Some(table) = self.table() {
                    self.selected = table
                        .selected
                        .and_then(|at| table.rows.get(at))
                        .map(|row| row.id.clone());
                }

                return outcome;
            }
        }

        KeyOutcome::Consumed
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;
    use crate::fetch::FetchError;

    const QUEUE: &str = include_str!("../../../proto/fixtures/gui/gui-check-queue.full.json");
    const RUNNING: &str = "001798200000000-101.json";
    const WAITING: &str = "001798200030000-102.json";

    struct Body(&'static str);

    impl Fetch for Body {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.to_owned())
        }
    }

    fn picked(id: &str) -> PerfChecks {
        let mut checks = PerfChecks::default();
        checks.refresh(&Body(QUEUE), &ViewKey::Checks);
        checks.select(id);
        checks
    }

    fn press(checks: &mut PerfChecks, name: &str) {
        let key = Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        };
        checks.key(&key);
    }

    fn sent(checks: &mut PerfChecks) -> Option<(&'static str, Json)> {
        checks
            .take_call()
            .map(|call| (call.action, Json::Object(call.args)))
    }

    #[test]
    fn only_a_waiting_check_in_queue_order_can_move() {
        let movable = |id: &str, column: Option<usize>| {
            let mut checks = picked(id);
            if let Some(column) = column {
                checks.sort_by(column);
            }
            checks.picked().map(|picked| picked.movable)
        };

        assert_eq!(
            [
                movable(WAITING, None),
                movable(RUNNING, None),
                movable(WAITING, Some(1))
            ],
            [Some(true), Some(false), Some(false)]
        );
    }

    #[rstest]
    #[case::up("K", "up")]
    #[case::down("J", "down")]
    #[case::top("T", "top")]
    #[case::bottom("B", "bottom")]
    fn a_move_key_asks_to_move_the_picked_waiting_check(#[case] key: &str, #[case] to: &str) {
        let mut checks = picked(WAITING);

        press(&mut checks, key);

        assert_eq!(
            sent(&mut checks),
            Some(("check-move", json!({"id": WAITING, "to": to})))
        );
    }

    #[test]
    fn a_running_check_does_not_move() {
        let mut checks = picked(RUNNING);

        press(&mut checks, "T");

        assert_eq!(sent(&mut checks), None);
    }

    #[rstest]
    #[case::confirmed("y", Some(("check-kill", json!({"id": WAITING}))))]
    #[case::kept("n", None)]
    fn a_kill_is_sent_only_after_it_is_confirmed(
        #[case] answer: &str,
        #[case] want: Option<(&'static str, Json)>,
    ) {
        let mut checks = picked(WAITING);
        press(&mut checks, "d");
        let before = sent(&mut checks);

        press(&mut checks, answer);

        assert_eq!((before, sent(&mut checks)), (None, want));
    }
}
