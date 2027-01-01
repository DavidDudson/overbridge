use ob_gui_api::{Key, KeyOutcome, Modifiers, Token, key_name};
use ob_proto::gui::{FindingSeverity, HeldFinding, HeldReview};

use crate::call::{ActionCall, review_toggle_call};
use crate::fetch::Fetch;
use crate::held::clean;
use crate::key::ViewKey;
use crate::lines::ViewLine;
use crate::slot::Slot;
use crate::table::{Cell, Column, Kind, Row, Table, TableState, Value};

/// The severity and state cells sort by rank, so their first sort puts the gravest and the kept on top.
pub const FINDING_COLUMNS: [Column; 4] = [
    Column {
        title: "severity",
        kind: Kind::Number,
    },
    Column {
        title: "file and line",
        kind: Kind::Text,
    },
    Column {
        title: "summary",
        kind: Kind::Text,
    },
    Column {
        title: "state",
        kind: Kind::Number,
    },
];

/// Where a finding's code is; no line when the PR moved past the commit it was counted on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingAt {
    pub file: String,
    pub line: Option<usize>,
}

/// A workspace's held findings as a table.
#[derive(Debug, Default)]
pub struct FindingsPane {
    ws: Option<String>,
    review: Slot<HeldReview>,
    state: TableState,
    stale: bool,
    call: Option<ActionCall>,
    sending: bool,
    refused: Option<String>,
}

impl FindingsPane {
    /// The read the pane wants now that `ws` is the workspace shown.
    pub fn want(&mut self, ws: Option<&str>) -> Option<ViewKey> {
        if self.ws.as_deref() != ws {
            *self = Self {
                ws: ws.map(str::to_owned),
                stale: true,
                ..Self::default()
            };
        }

        std::mem::take(&mut self.stale)
            .then(|| self.ws.clone().map(ViewKey::Held))
            .flatten()
    }

    #[must_use]
    pub fn ws(&self) -> Option<&str> {
        self.ws.as_deref()
    }

    /// True when the change is to the workspace shown.
    pub fn changed(&mut self, ws: &str) -> bool {
        let shown = self.ws.as_deref() == Some(ws);
        self.stale |= shown;

        shown
    }

    pub const fn stale(&mut self) {
        self.stale = true;
    }

    /// Returns whether to redraw.
    pub fn apply(&mut self, ws: &str, fetch: &dyn Fetch) -> bool {
        if self.ws.as_deref() != Some(ws) {
            return false;
        }
        let before = self.held_at();
        let redraw = self.review.refresh(fetch, &ViewKey::Held(ws.to_owned()));
        // a new hold numbers its findings afresh, so the picked id would name another one
        if before.is_some() && before != self.held_at() {
            self.state.deselect();
        }

        redraw
    }

    fn held_at(&self) -> Option<String> {
        let held = self.review.model()?.held.as_ref()?;

        Some(held.at.clone())
    }

    fn findings(&self) -> &[HeldFinding] {
        self.review
            .model()
            .and_then(|review| review.held.as_ref())
            .map_or(&[], |held| held.findings.as_slice())
    }

    #[must_use]
    pub fn table(&self) -> Table {
        let rows = self
            .findings()
            .iter()
            .map(|found| self.row(found))
            .collect();

        self.state.table(&FINDING_COLUMNS, rows)
    }

    fn row(&self, found: &HeldFinding) -> Row {
        let (tier, rank, token) = match found.severity {
            FindingSeverity::ChangeRequested => ("change", 2, Token::StatusFailed),
            FindingSeverity::Nit => ("nit", 1, Token::StatusAttention),
            FindingSeverity::Future | FindingSeverity::Unknown => ("future", 0, Token::InkMuted),
        };
        let commented = self.review.model().is_some_and(|review| {
            review
                .drafts
                .iter()
                .any(|draft| draft.finding == Some(found.id))
        });
        let (state, order, state_token) = match (found.send, commented) {
            // the comment is posted whether or not its finding is kept
            (_, true) => ("comment", 1, Token::Ink),
            (false, false) => ("dropped", 0, Token::InkMuted),
            (true, false) => ("kept", 2, Token::Ink),
        };
        let file = clean(&found.file);
        let summary = clean(&found.summary);
        let cell = |value, text: String, token| Cell {
            value: Some(value),
            text,
            token,
            hover: None,
        };

        Row {
            id: found.id.to_string(),
            cells: vec![
                cell(Value::Number(rank), tier.to_owned(), token),
                cell(
                    Value::Text(format!("{file}\0{:020}", found.line)),
                    // the column is narrow, and the line must stay in view: the detail has the path
                    format!(
                        "{}:{}",
                        file.rsplit('/').next().unwrap_or(&file),
                        found.line
                    ),
                    Token::Ink,
                ),
                cell(Value::Text(summary.clone()), summary, Token::Ink),
                cell(Value::Number(order), state.to_owned(), state_token),
            ],
        }
    }

    fn picked(&self) -> Option<&HeldFinding> {
        let table = self.table();
        let id = &table.rows.get(table.selected?)?.id;

        self.findings()
            .iter()
            .find(|found| found.id.to_string() == *id)
    }

    /// The code of the picked finding.
    #[must_use]
    pub fn at(&self) -> Option<FindingAt> {
        let found = self.picked()?;
        // lines counted on an older head would point at other code
        let moved = self
            .review
            .model()
            .is_some_and(|review| review.new_commits == Some(true));

        Some(FindingAt {
            file: found.file.clone(),
            line: usize::try_from(found.line)
                .ok()
                .filter(|line| *line > 0 && !moved),
        })
    }

    pub fn select(&mut self, id: &str) {
        self.state.select(id);
    }

    pub fn sort_by(&mut self, column: usize) {
        self.state.sort_by(&FINDING_COLUMNS, column);
    }

    /// Keeps a dropped finding, or drops a kept one.
    pub fn toggle(&mut self) {
        let Some((id, keep)) = self
            .picked()
            .map(|found| (found.id.to_string(), !found.send))
        else {
            return;
        };
        self.send(&id, keep);
    }

    /// Keeps every finding, or drops them all when every one is kept.
    pub fn toggle_all(&mut self) {
        let keep = !self.findings().iter().all(|found| found.send);
        if !self.findings().is_empty() {
            self.send("all", keep);
        }
    }

    fn send(&mut self, id: &str, keep: bool) {
        let at = self
            .review
            .model()
            .and_then(|review| review.held.as_ref())
            .map(|held| held.at.as_str());
        if let (false, Some(ws), Some(at)) = (self.sending, &self.ws, at) {
            self.call = Some(review_toggle_call(ws, id, keep, at));
            self.sending = true;
            self.refused = None;
        }
    }

    pub const fn take_call(&mut self) -> Option<ActionCall> {
        self.call.take()
    }

    /// The answer to the call taken for `ws`.
    pub fn posted(&mut self, ws: &str, result: &Result<String, String>) {
        if self.ws.as_deref() == Some(ws) {
            self.sending = false;
            self.refused = result.as_ref().err().cloned();
            self.stale = true;
        }
    }

    /// Move, sort, keep (space) and drop or keep all (`a`).
    pub fn key(&mut self, key: &Key) -> KeyOutcome {
        let shifted = key.modifiers == Modifiers::SHIFT;
        if key.modifiers != Modifiers::NONE && !shifted {
            return KeyOutcome::Ignored;
        }
        match key_name(key).as_str() {
            " " | "space" if !shifted => self.toggle(),
            "a" if !shifted => self.toggle_all(),
            _ => {
                let table = self.table();
                return self.state.key(key, &table);
            }
        }

        KeyOutcome::Consumed
    }

    /// What stands where the table has no rows, and any failure.
    #[must_use]
    pub fn status(&self) -> Vec<ViewLine> {
        let empty = match self.review.model() {
            None if self.review.error().is_none() => Some("Reading the findings\u{2026}"),
            Some(review) if review.held.is_none() => Some("Nothing is held yet"),
            Some(_) if self.findings().is_empty() => Some("Nothing found"),
            None | Some(_) => None,
        };

        empty
            .map(|text| ViewLine::plain(text, Token::InkMuted))
            .into_iter()
            .chain(
                self.review
                    .error()
                    .into_iter()
                    .chain(self.refused.as_deref())
                    .map(ViewLine::fault),
            )
            .collect()
    }

    /// The picked finding in full.
    #[must_use]
    pub fn detail(&self) -> Vec<ViewLine> {
        self.picked().map_or_else(Vec::new, |found| {
            let place = format!("{}:{}", found.file, found.line);

            [&place, &found.summary, &found.detail, &found.suggestion]
                .into_iter()
                .filter(|text| !text.is_empty())
                .map(|text| ViewLine::plain(clean(text), Token::Ink))
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value as Json, json};

    use super::*;
    use crate::fetch::FetchError;

    const HELD: &str = include_str!("../../../proto/fixtures/gui/gui-held.full.json");
    const WS: &str = "app-review-7";
    const AT: &str = "2026-01-04T00:00:00.000Z";

    struct Served(String);

    impl Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.clone())
        }
    }

    fn shown(edit: impl FnOnce(&mut Json)) -> FindingsPane {
        let mut body: Json = serde_json::from_str(HELD).expect("fixture");
        edit(&mut body);
        let mut pane = FindingsPane::default();
        pane.want(Some(WS));
        pane.apply(WS, &Served(body.to_string()));
        pane
    }

    fn two(body: &mut Json) {
        body["drafts"] = json!([]);
        body["newCommits"] = json!(false);
        body["held"]["findings"] = json!([
            {"id": 0, "severity": "nit", "persona": "p", "file": "b.rs", "line": 9,
             "summary": "name", "detail": "", "suggestion": "", "send": false},
            {"id": 1, "severity": "change-requested", "persona": "p", "file": "a.rs", "line": 4,
             "summary": "loop", "detail": "", "suggestion": "", "send": true},
        ]);
    }

    fn press(pane: &mut FindingsPane, name: &str) {
        pane.key(&Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        });
    }

    fn texts(pane: &FindingsPane) -> Vec<Vec<String>> {
        pane.table()
            .rows
            .into_iter()
            .map(|row| row.cells.into_iter().map(|cell| cell.text).collect())
            .collect()
    }

    #[test]
    fn a_row_says_severity_place_summary_and_state() {
        assert_eq!(
            texts(&shown(two)),
            [
                ["nit", "b.rs:9", "name", "dropped"],
                ["change", "a.rs:4", "loop", "kept"],
            ]
        );
    }

    #[test]
    fn a_dropped_finding_with_a_comment_still_reads_as_one() {
        let pane = shown(|body| {
            two(body);
            body["drafts"] = json!([{"id": 0, "file": "b.rs", "line": 9, "left": false,
                "stale": false, "finding": 0, "body": "rename it"}]);
        });

        assert_eq!(texts(&pane)[0][3], "comment");
    }

    #[rstest]
    #[case::same_hold("", Some(1))]
    #[case::new_hold("later", None)]
    fn the_pick_lasts_as_long_as_its_hold(#[case] held_at: &str, #[case] picked: Option<usize>) {
        let mut pane = shown(two);
        pane.select("0");
        let mut body: Json = serde_json::from_str(HELD).expect("fixture");
        two(&mut body);
        if !held_at.is_empty() {
            body["held"]["at"] = json!(held_at);
        }

        pane.apply(WS, &Served(body.to_string()));

        assert_eq!(pane.table().selected.map(|_| 1), picked);
    }

    #[rstest]
    #[case::severity_gravest_first(0, ["1", "0"])]
    #[case::place(1, ["1", "0"])]
    #[case::summary(2, ["1", "0"])]
    #[case::state_kept_first(3, ["1", "0"])]
    fn a_column_sorts_the_rows(#[case] column: usize, #[case] want: [&str; 2]) {
        let mut pane = shown(two);

        pane.sort_by(column);

        let ids: Vec<_> = pane.table().rows.into_iter().map(|row| row.id).collect();
        assert_eq!(ids, want);
    }

    #[rstest]
    #[case::same_head(false, Some(4))]
    #[case::moved_head(true, None)]
    fn the_picked_row_names_its_code(#[case] moved: bool, #[case] line: Option<usize>) {
        let mut pane = shown(|body| {
            two(body);
            if moved {
                body["newCommits"] = json!(true);
            }
        });

        pane.select("1");

        assert_eq!(
            pane.at(),
            Some(FindingAt {
                file: "a.rs".to_owned(),
                line,
            })
        );
    }

    #[rstest]
    #[case::keep_the_dropped(&["j", "space"], "0", true)]
    #[case::drop_the_kept(&["j", "j", "space"], "1", false)]
    #[case::keep_all(&["a"], "all", true)]
    fn a_key_keeps_or_drops(#[case] keys: &[&str], #[case] id: &str, #[case] keep: bool) {
        let mut pane = shown(two);

        for name in keys {
            press(&mut pane, name);
        }

        assert_eq!(pane.take_call(), Some(review_toggle_call(WS, id, keep, AT)));
    }

    #[test]
    fn a_second_toggle_waits_for_the_first_answer_which_rereads() {
        let mut pane = shown(two);
        press(&mut pane, "a");
        pane.take_call();
        press(&mut pane, "a");
        let waiting = pane.take_call();

        pane.posted(WS, &Ok(String::new()));

        assert_eq!(
            (waiting, pane.want(Some(WS))),
            (None, Some(ViewKey::Held(WS.to_owned())))
        );
    }
}
