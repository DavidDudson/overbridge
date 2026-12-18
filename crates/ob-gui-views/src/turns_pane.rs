//! The turns pane: a workspace's turns as a cursor-driven tree, built for `ob_gui_api::Pane`.
//!
//! State and logic live here with no toolkit; the shell draws the [`ViewLine`]s and carries out the diff the pane
//! asks for. The pane reads nothing by itself: the shell calls [`TurnsPane::refresh`] when a `changed` frame names
//! `turns/<ws>`.

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::Turns;

use crate::fetch::Fetch;
use crate::key::ViewKey;
use crate::lines::{Span, ViewLine, error_line, step};
use crate::slot::Slot;
use crate::turns::{Open, OpenDiff, Row, open_diff, tree};

/// The change of one file in one turn, which the shell shows in the diff pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffTarget {
    /// The workspace.
    pub ws: String,
    /// The repo.
    pub repo: String,
    /// The file, relative to the repo.
    pub path: String,
    /// The start of the turn, which names the change.
    pub turn_at: u64,
}

impl From<OpenDiff<'_>> for DiffTarget {
    fn from(diff: OpenDiff<'_>) -> Self {
        Self {
            ws: diff.ws.to_owned(),
            repo: diff.repo.to_owned(),
            path: diff.path.to_owned(),
            turn_at: diff.turn_at,
        }
    }
}

/// The turns of one workspace.
#[derive(Debug)]
pub struct TurnsPane {
    ws: String,
    slot: Slot<Turns>,
    open: Open,
    cursor: usize,
    wanted: Option<DiffTarget>,
}

impl TurnsPane {
    /// An empty pane for `ws`; nothing shows until the first [`refresh`](Self::refresh).
    #[must_use]
    pub fn new(ws: &str) -> Self {
        Self {
            ws: ws.to_owned(),
            slot: Slot::new(),
            open: Open::default(),
            cursor: 0,
            wanted: None,
        }
    }

    /// The view this pane reads, which a `changed` frame names.
    #[must_use]
    pub fn view_key(&self) -> ViewKey {
        ViewKey::Turns(self.ws.clone())
    }

    /// Reads the turns again. Returns whether anything to draw changed.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        let key = self.view_key();
        let changed = self.slot.refresh(fetch, &key);
        self.cursor = step(self.cursor, 0, self.rows().len());

        changed
    }

    /// The diff the user asked for since the last call, once.
    pub const fn take_diff(&mut self) -> Option<DiffTarget> {
        self.wanted.take()
    }

    fn rows(&self) -> Vec<Row<'_>> {
        self.slot
            .model()
            .map_or_else(Vec::new, |model| tree(model, &self.open))
    }

    fn move_cursor(&mut self, delta: isize) {
        let len = self.rows().len();
        self.cursor = step(self.cursor, delta, len);
    }

    /// The turn a row belongs to: the row itself for a turn, the nearest turn above for a repo or file.
    fn turn_at(&self, rows: &[Row<'_>]) -> Option<u64> {
        rows.get(..=self.cursor)?
            .iter()
            .rev()
            .find_map(|row| match row {
                Row::Turn { turn, .. } => Some(turn.at),
                Row::Repo { .. } | Row::File { .. } => None,
            })
    }

    fn set_open(&mut self, want_open: bool) {
        let rows = self.rows();
        let Some(at) = self.turn_at(&rows) else {
            return;
        };
        let turn_row = rows
            .iter()
            .position(|row| matches!(row, Row::Turn { turn, .. } if turn.at == at));
        drop(rows);
        if self.open.is_open(&self.ws, at) != want_open {
            self.open.toggle(&self.ws, at);
        }
        if let (false, Some(row)) = (want_open, turn_row) {
            self.cursor = row;
        }
    }

    fn enter(&mut self) {
        let rows = self.rows();
        let wanted = match rows.get(self.cursor) {
            Some(Row::Turn { open, .. }) => Err(!*open),
            Some(row @ Row::File { .. }) => Ok(self
                .slot
                .model()
                .and_then(|model| open_diff(model, row))
                .map(DiffTarget::from)),
            Some(Row::Repo { .. }) | None => return,
        };
        drop(rows);
        match wanted {
            Ok(target) => self.wanted = target.or_else(|| self.wanted.take()),
            Err(want_open) => self.set_open(want_open),
        }
    }

    /// The lines of the tree, with the cursor on one.
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        let mut out: Vec<ViewLine> = self.slot.error().map(error_line).into_iter().collect();
        let rows = self.rows();
        if rows.is_empty() && self.slot.error().is_none() {
            out.push(ViewLine::plain("no turns yet", Token::MutedForeground));
        }
        let cursor = self.cursor.min(rows.len().saturating_sub(1));
        for (index, row) in rows.iter().enumerate() {
            let mut line = row_line(row);
            line.selected = index == cursor;
            out.push(line);
        }

        out
    }
}

fn counts(added: u64, deleted: u64) -> [Span; 2] {
    [
        Span::new(format!(" +{added}"), Token::Success),
        Span::new(format!(" -{deleted}"), Token::Danger),
    ]
}

/// Whole milliseconds as `850ms`, `3.5s` or `2m05s`.
fn took_text(ms: u64) -> String {
    if ms < 1000 {
        return format!("{ms}ms");
    }
    if ms < 60_000 {
        return format!("{}.{}s", ms / 1000, ms % 1000 / 100);
    }
    let secs = ms / 1000;

    format!("{}m{:02}s", secs / 60, secs % 60)
}

fn row_line(row: &Row<'_>) -> ViewLine {
    let mut spans = Vec::new();
    match row {
        Row::Turn {
            prompt,
            took_ms,
            added,
            deleted,
            open,
            ..
        } => {
            spans.push(Span::new(
                if *open { "v " } else { "> " },
                Token::MutedForeground,
            ));
            spans.push(Span::new(prompt.as_str(), Token::Foreground));
            match took_ms {
                Some(ms) => spans.push(Span::new(
                    format!("  {}", took_text(*ms)),
                    Token::MutedForeground,
                )),
                None => spans.push(Span::new("  running", Token::Warning)),
            }
            spans.extend(counts(*added, *deleted));
        }
        Row::Repo {
            repo,
            added,
            deleted,
        } => {
            spans.push(Span::new(format!("    {repo}"), Token::Accent));
            spans.extend(counts(*added, *deleted));
        }
        Row::File { file, .. } => {
            spans.push(Span::new(
                format!("        {}", file.path),
                Token::Foreground,
            ));
            spans.extend(counts(file.added, file.deleted));
        }
    }

    ViewLine {
        spans,
        selected: false,
    }
}

impl Pane<Vec<ViewLine>> for TurnsPane {
    fn title(&self) -> String {
        format!("turns {}", self.ws)
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        match key_name(key).as_str() {
            "down" | "j" => self.move_cursor(1),
            "up" | "k" => self.move_cursor(-1),
            "right" | "l" => self.set_open(true),
            "left" | "h" => self.set_open(false),
            "enter" => self.enter(),
            _other => return KeyOutcome::Ignored,
        }

        KeyOutcome::Consumed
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

    const BODY: &str = r#"{"ws":"ws1","turns":[
        {"at":1000,"endedAt":4500,"prompt":"first\nsecond","files":[
            {"repo":"b","path":"x.rs","added":3,"deleted":1},
            {"repo":"a","path":"y.rs","added":2,"deleted":0}]},
        {"at":9000,"prompt":"now","files":[]}]}"#;

    struct Served(Result<String, FetchError>);

    impl Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            self.0.clone()
        }
    }

    fn press(pane: &mut TurnsPane, names: &[&str]) {
        for name in names {
            let key = Key {
                name: (*name).to_owned(),
                modifiers: Modifiers::NONE,
            };
            assert_eq!(pane.key(&key), KeyOutcome::Consumed, "key {name}");
        }
    }

    fn texts(pane: &mut TurnsPane) -> Vec<String> {
        pane.view().iter().map(ViewLine::text).collect()
    }

    fn loaded() -> TurnsPane {
        let mut pane = TurnsPane::new("ws1");
        assert!(pane.refresh(&Served(Ok(BODY.to_owned()))));
        pane
    }

    #[test]
    fn turns_show_newest_first_and_enter_opens_files_down_to_a_diff_request() {
        let mut pane = loaded();
        assert_eq!(
            texts(&mut pane),
            ["> now  running +0 -0", "> first  3.5s +5 -1"]
        );

        press(&mut pane, &["down", "enter", "down", "down"]);
        assert_eq!(
            texts(&mut pane),
            [
                "> now  running +0 -0",
                "v first  3.5s +5 -1",
                "    a +2 -0",
                "        y.rs +2 -0",
                "    b +3 -1",
                "        x.rs +3 -1",
            ]
        );
        assert_eq!(pane.take_diff(), None);

        press(&mut pane, &["enter"]);
        assert_eq!(
            pane.take_diff(),
            Some(DiffTarget {
                ws: "ws1".to_owned(),
                repo: "a".to_owned(),
                path: "y.rs".to_owned(),
                turn_at: 1000
            })
        );
        assert_eq!(pane.take_diff(), None);
    }

    #[test]
    fn left_on_a_file_closes_its_turn_and_puts_the_cursor_on_it() {
        let mut pane = loaded();
        press(&mut pane, &["down", "right", "down", "down", "left"]);

        let lines = pane.view();
        let selected: Vec<String> = lines
            .iter()
            .filter(|line| line.selected)
            .map(ViewLine::text)
            .collect();
        assert_eq!(selected, ["> first  3.5s +5 -1"]);
        assert_eq!(lines.len(), 2);
    }

    #[rstest]
    #[case::up_at_the_top(&["up", "up"], 0)]
    #[case::down_past_the_end(&["down", "down", "down", "j"], 1)]
    fn the_cursor_stays_on_a_row(#[case] keys: &[&str], #[case] want: usize) {
        let mut pane = loaded();
        press(&mut pane, keys);

        let at: Vec<usize> = pane
            .view()
            .iter()
            .enumerate()
            .filter_map(|(index, line)| line.selected.then_some(index))
            .collect();
        assert_eq!(at, [want]);
    }

    #[test]
    fn a_failed_read_keeps_the_last_turns_under_an_error_line() {
        let mut pane = loaded();
        let down = Served(Err(FetchError::Unavailable("socket closed".to_owned())));

        assert!(pane.refresh(&down));

        assert_eq!(
            texts(&mut pane),
            [
                "! server unavailable: socket closed",
                "> now  running +0 -0",
                "> first  3.5s +5 -1"
            ]
        );
    }

    #[test]
    fn an_empty_pane_says_so_and_the_shell_keys_pass_through() {
        let mut pane = TurnsPane::new("ws1");
        assert_eq!(texts(&mut pane), ["no turns yet"]);

        let quit = Key {
            name: "q".to_owned(),
            modifiers: Modifiers::CTRL,
        };
        assert_eq!(pane.key(&quit), KeyOutcome::Ignored);
        assert_eq!(pane.title(), "turns ws1");
        assert_eq!(pane.view_key(), ViewKey::Turns("ws1".to_owned()));
    }

    #[test]
    fn a_shorter_refresh_pulls_the_cursor_back_onto_a_row_and_text_loses_control_bytes() {
        let mut pane = loaded();
        press(&mut pane, &["down", "right", "down", "down", "down"]);
        let short = r#"{"ws":"ws1","turns":[{"at":1,"prompt":"p\tq","files":[]}]}"#;

        assert!(pane.refresh(&Served(Ok(short.to_owned()))));
        press(&mut pane, &["enter"]);

        assert_eq!(texts(&mut pane), ["v pq  running +0 -0"]);
    }

    #[rstest]
    #[case(850, "850ms")]
    #[case(3500, "3.5s")]
    #[case(125_000, "2m05s")]
    fn a_run_time_reads_in_the_nearest_unit(#[case] ms: u64, #[case] want: &str) {
        assert_eq!(took_text(ms), want);
    }
}
