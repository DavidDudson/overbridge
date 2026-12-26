//! A workspace's turns as a cursor-driven tree.
//!
//! The shell draws the lines, carries out the diff the pane asks for, and calls [`TurnsPane::refresh`] when a `changed` frame
//! names `turns/<ws>`; the pane reads nothing by itself.

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::{Turn, Turns};

use crate::fetch::Fetch;
use crate::key::ViewKey;
use crate::lines::{Span, ViewLine, error_line, step};
use crate::slot::Slot;
use crate::turns::{Open, OpenDiff, Row, open_diff, tree};

/// One file change of one turn, for the diff pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffTarget {
    pub ws: String,
    pub repo: String,
    /// Relative to the repo.
    pub path: String,
    /// Turn start, which names the change.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnsIntent {
    Diff(DiffTarget),
    Edit(DiffTarget),
    Turn {
        ws: String,
        turn_at: u64,
    },
    /// The selection moved: repoint a diff that is on screen, taking nothing else.
    Follow {
        ws: String,
        turn_at: u64,
        /// `(repo, path)` of the file to land on.
        file: Option<(String, String)>,
    },
    ToggleEverything,
    ToggleContext,
    Close,
}

const LATEST: usize = 3;
const PROMPT: usize = 44;

#[derive(Debug, Clone, Copy)]
enum Hit {
    Row(usize),
    ShowAll,
    Nothing,
}

#[derive(Debug)]
pub struct TurnsPane {
    ws: String,
    slot: Slot<Turns>,
    open: Open,
    cursor: usize,
    all: bool,
    totals: bool,
    wanted: Option<TurnsIntent>,
    /// The last window a read carried: a running turn has no reading to size it by.
    window: Option<u64>,
}

impl TurnsPane {
    /// Empty until the first [`refresh`](Self::refresh).
    #[must_use]
    pub fn new(ws: &str) -> Self {
        Self {
            ws: ws.to_owned(),
            slot: Slot::new(),
            open: Open::default(),
            cursor: 0,
            all: false,
            totals: false,
            wanted: None,
            window: None,
        }
    }

    #[must_use]
    pub fn view_key(&self) -> ViewKey {
        ViewKey::Turns(self.ws.clone())
    }

    /// Returns whether to redraw.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        let key = self.view_key();
        let changed = self.slot.refresh(fetch, &key);
        self.window = self
            .slot
            .model()
            .and_then(|model| model.context_window)
            .or(self.window);
        self.cursor = step(self.cursor, 0, self.rows().len());

        changed
    }

    pub const fn take_intent(&mut self) -> Option<TurnsIntent> {
        self.wanted.take()
    }

    fn count(&self) -> usize {
        self.slot.model().map_or(0, |model| model.turns.len())
    }

    fn rows(&self) -> Vec<Row<'_>> {
        let limit = if self.all { usize::MAX } else { LATEST };
        let mut turns = 0;
        self.slot
            .model()
            .map_or_else(Vec::new, |model| tree(model, &self.open))
            .into_iter()
            .take_while(|row| {
                turns = usize::saturating_add(turns, usize::from(matches!(row, Row::Turn { .. })));
                turns <= limit
            })
            .collect()
    }

    fn move_cursor(&mut self, delta: isize) {
        let len = self.rows().len();
        self.cursor = step(self.cursor, delta, len);
    }

    /// The row itself for a turn, the nearest turn above for a repo or file.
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

    fn toggle_open(&mut self) {
        let rows = self.rows();
        let Some(at) = self.turn_at(&rows) else {
            return;
        };
        drop(rows);
        self.set_open(!self.open.is_open(&self.ws, at));
    }

    fn target(&self) -> Option<DiffTarget> {
        let model = self.slot.model()?;
        let rows = self.rows();
        match rows.get(self.cursor)? {
            row @ Row::File { .. } => open_diff(model, row).map(DiffTarget::from),
            Row::Turn { turn, .. } => turn.files.first().map(|file| DiffTarget {
                ws: model.ws.clone(),
                repo: file.repo.clone(),
                path: file.path.clone(),
                turn_at: turn.at,
            }),
            Row::Repo { .. } => None,
        }
    }

    fn ask(&mut self, intent: fn(DiffTarget) -> TurnsIntent) {
        if let Some(target) = self.target() {
            self.wanted = Some(intent(target));
        }
    }

    fn ask_diff(&mut self) {
        let intent = self
            .target()
            .map(TurnsIntent::Diff)
            .or_else(|| self.fileless_turn());
        if intent.is_some() {
            self.wanted = intent;
        }
    }

    fn follow(&self) -> Option<TurnsIntent> {
        if let Some(target) = self.target() {
            return Some(TurnsIntent::Follow {
                ws: target.ws,
                turn_at: target.turn_at,
                file: Some((target.repo, target.path)),
            });
        }
        let ws = self.slot.model()?.ws.clone();
        match self.rows().get(self.cursor)? {
            Row::Turn { turn, .. } => Some(TurnsIntent::Follow {
                ws,
                turn_at: turn.at,
                file: None,
            }),
            Row::Repo { .. } | Row::File { .. } => None,
        }
    }

    fn fileless_turn(&self) -> Option<TurnsIntent> {
        let ws = self.slot.model()?.ws.clone();
        match self.rows().get(self.cursor)? {
            Row::Turn { turn, .. } => Some(TurnsIntent::Turn {
                ws,
                turn_at: turn.at,
            }),
            Row::Repo { .. } | Row::File { .. } => None,
        }
    }

    #[must_use]
    pub fn summary(&self, open: bool) -> ViewLine {
        let mark = if open { "v " } else { "> " };
        let mut spans = vec![Span::new(mark, Token::InkMuted)];
        let current = self.slot.model().and_then(|model| model.turns.last());
        let count = self.count();
        let noun = if count == 1 { "turn" } else { "turns" };
        spans.push(Span::new(format!("{count} {noun}"), Token::InkBright));
        if let Some(turn) = current {
            let prompt = first_line(turn.prompt.as_deref());
            spans.push(Span::new(format!("  {}", fit(&prompt)), Token::Ink));
            let took = turn
                .ended_at
                .map(|end| format!("  {}", took_text(end.saturating_sub(turn.at))));
            spans.push(took.map_or_else(
                || Span::new("  running", Token::StatusRunning),
                |text| Span::new(text, Token::InkMuted),
            ));
        }

        ViewLine {
            spans,
            selected: false,
        }
    }

    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        self.drawn().into_iter().map(|(line, _)| line).collect()
    }

    pub fn click(&mut self, line: usize) {
        match self.drawn().get(line).map(|(_, hit)| *hit) {
            Some(Hit::Row(index)) => {
                self.cursor = index;
                match self.rows().get(index) {
                    Some(Row::Turn { .. }) => {
                        self.toggle_open();
                        self.ask_diff();
                    }
                    Some(Row::File { .. }) => self.ask(TurnsIntent::Edit),
                    Some(Row::Repo { .. }) | None => {}
                }
            }
            Some(Hit::ShowAll) => self.toggle_all(),
            Some(Hit::Nothing) | None => {}
        }
    }

    fn toggle_all(&mut self) {
        self.all = !self.all;
        self.move_cursor(0);
    }

    fn drawn(&self) -> Vec<(ViewLine, Hit)> {
        let plain = |line: ViewLine| (line, Hit::Nothing);
        let mut out: Vec<(ViewLine, Hit)> = self
            .slot
            .error()
            .map(error_line)
            .map(plain)
            .into_iter()
            .collect();
        let rows = self.rows();
        if rows.is_empty() {
            if self.slot.error().is_none() {
                out.push(plain(ViewLine::plain("No turns yet", Token::InkMuted)));
            }

            return out;
        }
        out.push(plain(ViewLine::plain(
            format!(
                "  {:<PROMPT$}{:>8}{:>8}{:>6}     Diff",
                "Prompt", "Time", "Context", "Tools"
            ),
            Token::InkMuted,
        )));
        let cursor = self.cursor.min(rows.len().saturating_sub(1));
        let window = self.window;
        let detail = |turn| detail_line(turn, window);
        let mut shown = None;
        for (index, row) in rows.iter().enumerate() {
            if let Row::Turn { turn, open, .. } = row {
                out.extend(shown.take().map(detail).map(plain));
                shown = open.then_some(*turn);
            }
            let mut line = row_line(row, window);
            line.selected = index == cursor;
            out.push((line, Hit::Row(index)));
        }
        out.extend(shown.map(detail).map(plain));
        if self.count() > LATEST {
            let words = if self.all {
                format!("a: show latest {LATEST}")
            } else {
                format!("a: show all {}", self.count())
            };
            out.push((ViewLine::plain(words, Token::InkMuted), Hit::ShowAll));
        }
        if self.totals {
            out.extend(self.total_lines().into_iter().map(plain));
        }

        out
    }

    fn total_lines(&self) -> Vec<ViewLine> {
        let mut out = vec![ViewLine::plain("Totals by category", Token::InkBright)];
        let categories = self.slot.model().map_or(&[][..], |model| &model.categories);
        out.extend(categories.iter().map(|total| {
            ViewLine::plain(
                format!(
                    "  {:<14}{:>4} turns{:>9}{:>8} tokens",
                    total.category.as_str(),
                    total.turns,
                    took_text(total.ms),
                    compact(total.tokens),
                ),
                Token::Ink,
            )
        }));

        out
    }
}
fn counts(added: u64, deleted: u64) -> [Span; 2] {
    [
        Span::new(format!(" +{added}"), Token::StatusDone),
        Span::new(format!(" -{deleted}"), Token::StatusFailed),
    ]
}

/// `850ms`, `3.5s` or `2m05s`.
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

fn fit(text: &str) -> String {
    let mut out: String = text
        .chars()
        .filter(|ch| !ch.is_control())
        .take(PROMPT)
        .collect();
    if text.chars().nth(PROMPT).is_some() {
        out.pop();
        out.push('…');
    }

    out
}

fn first_line(prompt: Option<&str>) -> String {
    prompt
        .and_then(|text| text.lines().next())
        .filter(|line| !line.is_empty())
        .unwrap_or("(no prompt)")
        .to_owned()
}

fn compact(count: u64) -> String {
    if count < 1000 {
        return count.to_string();
    }
    if count < 1_000_000 {
        return format!("{}k", count / 1000);
    }

    format!("{}.{}M", count / 1_000_000, count % 1_000_000 / 100_000)
}

/// `3.2%` under ten percent of the window, else `12%`.
fn share(count: u64, window: u64) -> String {
    let tenths = count
        .saturating_mul(1000)
        .saturating_add(window / 2)
        .checked_div(window)
        .unwrap_or(0);
    if tenths < 100 {
        return format!("{}.{}%", tenths / 10, tenths % 10);
    }

    format!("{}%", tenths.saturating_add(5) / 10)
}

fn context_text(added: Option<i64>, window: Option<u64>) -> String {
    added.map_or_else(
        || "-".to_owned(),
        |count| {
            let sign = if count < 0 { "-" } else { "+" };
            let size = count.unsigned_abs();
            let amount = window.map_or_else(|| compact(size), |window| share(size, window));

            format!("{sign}{amount}")
        },
    )
}

fn checks_span(turn: &Turn) -> Span {
    match turn.checks {
        None => Span::new("  - ", Token::InkMuted),
        Some(checks) if checks.failed > 0 => Span::new("  ✗ ", Token::StatusFailed),
        Some(_) => Span::new("  ✓ ", Token::StatusDone),
    }
}

fn detail_line(turn: &Turn, window: Option<u64>) -> ViewLine {
    let mut words = Vec::new();
    if turn.files.is_empty() {
        words.push("No files changed.".to_owned());
    }
    if let Some(after) = turn.context_after {
        words.push(window.map_or_else(
            || format!("Context was {} after this turn.", compact(after)),
            |window| format!("Context in use after this turn: {}.", share(after, window)),
        ));
    }
    words.push(turn.checks.map_or_else(
        || "No checks.".to_owned(),
        |checks| format!("Checks: {} run, {} failed.", checks.run, checks.failed),
    ));

    ViewLine::plain(format!("    {}", words.join(" ")), Token::InkMuted)
}

fn row_line(row: &Row<'_>, window: Option<u64>) -> ViewLine {
    let mut spans = Vec::new();
    match row {
        Row::Turn {
            turn,
            prompt,
            took_ms,
            added,
            deleted,
            open,
        } => {
            spans.push(Span::new(if *open { "v " } else { "> " }, Token::InkMuted));
            spans.push(Span::new(format!("{:<PROMPT$}", fit(prompt)), Token::Ink));
            match took_ms {
                Some(ms) => {
                    spans.push(Span::new(format!("{:>8}", took_text(*ms)), Token::InkMuted));
                }
                None => spans.push(Span::new(format!("{:>8}", "running"), Token::StatusRunning)),
            }
            let calls: u64 = turn.tools.iter().map(|tool| tool.calls).sum();
            spans.push(Span::new(
                format!("{:>8}{calls:>6}", context_text(turn.context_added, window)),
                Token::InkMuted,
            ));
            spans.push(checks_span(turn));
            spans.extend(counts(*added, *deleted));
        }
        Row::Repo {
            repo,
            added,
            deleted,
        } => {
            spans.push(Span::new(format!("    {repo}"), Token::InkBright));
            spans.extend(counts(*added, *deleted));
        }
        Row::File { file, .. } => {
            spans.push(Span::new(format!("        {}", file.path), Token::Ink));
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
        format!("Turns {}", self.ws)
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let before = self.cursor;
        match key_name(key).as_str() {
            "down" | "j" => self.move_cursor(1),
            "up" | "k" => self.move_cursor(-1),
            "right" | "l" => self.set_open(true),
            "left" | "h" => self.set_open(false),
            " " => self.toggle_open(),
            "enter" | "d" => self.ask_diff(),
            "e" => self.ask(TurnsIntent::Edit),
            "a" => self.toggle_all(),
            "t" => self.totals = !self.totals,
            "m" => self.wanted = Some(TurnsIntent::ToggleEverything),
            "c" => self.wanted = Some(TurnsIntent::ToggleContext),
            "escape" => self.wanted = Some(TurnsIntent::Close),
            _other => return KeyOutcome::Ignored,
        }
        if self.cursor != before {
            self.wanted = self.follow().or_else(|| self.wanted.take());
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

    fn selected(pane: &mut TurnsPane) -> Vec<String> {
        pane.view()
            .iter()
            .filter(|line| line.selected)
            .map(ViewLine::text)
            .collect()
    }

    const NOW: &str =
        "> now                                          running       -     0  -  +0 -0";
    const FIRST: &str =
        "> first                                           3.5s       -     0  -  +5 -1";
    const HEADER: &str =
        "  Prompt                                          Time Context Tools     Diff";

    fn target(repo: &str, path: &str) -> DiffTarget {
        DiffTarget {
            ws: "ws1".to_owned(),
            repo: repo.to_owned(),
            path: path.to_owned(),
            turn_at: 1000,
        }
    }

    #[test]
    fn the_summary_counts_turns_and_names_the_current_one() {
        assert_eq!(loaded().summary(false).text(), "> 2 turns  now  running");
    }

    #[test]
    fn space_opens_a_turns_files_by_repo_and_a_file_asks_for_its_diff_or_editor() {
        let mut pane = loaded();
        assert_eq!(texts(&mut pane), [HEADER, NOW, FIRST]);

        press(&mut pane, &["down", "space", "down", "down"]);
        assert_eq!(
            texts(&mut pane)[3..],
            [
                "    a +2 -0",
                "        y.rs +2 -0",
                "    b +3 -1",
                "        x.rs +3 -1",
                "    No checks.",
            ]
        );
        assert_eq!(pane.take_intent(), Some(follow(1000, Some(("a", "y.rs")))));

        press(&mut pane, &["enter"]);
        assert_eq!(
            pane.take_intent(),
            Some(TurnsIntent::Diff(target("a", "y.rs")))
        );
        press(&mut pane, &["e"]);
        assert_eq!(
            pane.take_intent(),
            Some(TurnsIntent::Edit(target("a", "y.rs")))
        );
    }

    #[rstest]
    #[case::enter("enter")]
    #[case::d("d")]
    fn a_turn_with_no_recorded_files_still_asks_for_its_diff(#[case] key: &str) {
        let mut pane = loaded();
        press(&mut pane, &[key]);

        assert_eq!(
            pane.take_intent(),
            Some(TurnsIntent::Turn {
                ws: "ws1".to_owned(),
                turn_at: 9000,
            })
        );
    }

    #[test]
    fn a_click_on_a_turn_with_no_recorded_files_asks_for_its_diff() {
        let mut pane = loaded();
        pane.click(1);

        assert!(matches!(
            pane.take_intent(),
            Some(TurnsIntent::Turn { turn_at: 9000, .. })
        ));
    }

    #[test]
    fn a_turn_with_no_recorded_files_has_nothing_to_edit() {
        let mut pane = loaded();
        press(&mut pane, &["e"]);

        assert_eq!(pane.take_intent(), None);
    }

    #[rstest]
    #[case::everything("m", TurnsIntent::ToggleEverything)]
    #[case::context("c", TurnsIntent::ToggleContext)]
    #[case::close("escape", TurnsIntent::Close)]
    fn a_view_key_asks_the_shell(#[case] key: &str, #[case] want: TurnsIntent) {
        let mut pane = loaded();
        press(&mut pane, &[key]);

        assert_eq!(pane.take_intent(), Some(want));
    }

    #[test]
    fn only_the_latest_three_turns_show_until_all_are_asked_for() {
        let body = r#"{"ws":"ws1","turns":[
            {"at":1,"endedAt":2,"prompt":"one","files":[]},
            {"at":3,"endedAt":4,"prompt":"two","files":[]},
            {"at":5,"endedAt":6,"prompt":"three","files":[]},
            {"at":7,"endedAt":8,"prompt":"four","files":[]}]}"#;
        let mut pane = TurnsPane::new("ws1");
        pane.refresh(&Served(Ok(body.to_owned())));

        assert_eq!(texts(&mut pane).len(), 5);
        assert_eq!(texts(&mut pane)[4], "a: show all 4");

        press(&mut pane, &["a", "down", "down", "down"]);
        assert_eq!(texts(&mut pane).len(), 6);
        press(&mut pane, &["a"]);
        assert!(selected(&mut pane)[0].starts_with("> two "));
    }

    #[rstest]
    #[case::small(6_400, 80_000, "+3.2%", "40%")]
    #[case::large(-24_000, 84_000, "-12%", "42%")]
    fn a_known_window_shows_context_as_a_share_of_it(
        #[case] added: i64,
        #[case] after: u64,
        #[case] row: &str,
        #[case] in_use: &str,
    ) {
        let body = format!(
            r#"{{"ws":"ws1","contextWindow":200000,"turns":[{{"at":0,"endedAt":1000,"prompt":"p",
            "files":[],"contextAdded":{added},"contextAfter":{after}}}]}}"#
        );
        let mut pane = TurnsPane::new("ws1");
        pane.refresh(&Served(Ok(body)));

        press(&mut pane, &["space"]);
        let lines = texts(&mut pane);

        assert_eq!(
            (
                lines[1].split_whitespace().nth(3),
                lines[2].contains(&format!("in use after this turn: {in_use}."))
            ),
            (Some(row), true)
        );
    }

    #[rstest]
    #[rstest]
    #[case::older_turn(&["j"], ("b", "x.rs"))]
    #[case::file(&["j", "space", "j", "j"], ("a", "y.rs"))]
    fn moving_the_selection_follows_it(#[case] keys: &[&str], #[case] file: (&str, &str)) {
        let mut pane = loaded();

        press(&mut pane, keys);

        assert_eq!(pane.take_intent(), Some(follow(1000, Some(file))));
    }

    #[test]
    fn moving_to_a_turn_with_no_recorded_files_follows_the_turn() {
        let mut pane = loaded();

        press(&mut pane, &["j", "k"]);

        assert_eq!(pane.take_intent(), Some(follow(9000, None)));
    }

    fn follow(turn_at: u64, file: Option<(&str, &str)>) -> TurnsIntent {
        TurnsIntent::Follow {
            ws: "ws1".to_owned(),
            turn_at,
            file: file.map(|(repo, path)| (repo.to_owned(), path.to_owned())),
        }
    }

    #[test]
    fn a_move_that_stays_put_follows_nothing() {
        let mut pane = loaded();

        press(&mut pane, &["k"]);

        assert_eq!(pane.take_intent(), None);
    }

    #[test]
    fn a_turn_row_shows_context_tool_calls_and_failed_checks_and_t_lists_totals() {
        let body = r#"{"ws":"ws1","turns":[{"at":0,"endedAt":1000,"prompt":"p","files":[],
            "tools":[{"tool":"Bash","calls":2},{"tool":"Read","calls":3}],
            "checks":{"run":2,"failed":1},"contextAdded":-4200,"contextAfter":84000}],
            "categories":[{"category":"implementing","turns":4,"ms":725000,"tokens":1200000,"output":1}]}"#;
        let mut pane = TurnsPane::new("ws1");
        pane.refresh(&Served(Ok(body.to_owned())));

        press(&mut pane, &["space", "t"]);

        assert_eq!(
            texts(&mut pane)[1..],
            [
                "v p                                               1.0s     -4k     5  ✗  +0 -0",
                "    No files changed. Context was 84k after this turn. Checks: 2 run, 1 failed.",
                "Totals by category",
                "  implementing     4 turns   12m05s    1.2M tokens",
            ]
        );
    }

    #[test]
    fn a_click_opens_a_turn_then_asks_to_edit_a_clicked_file() {
        let mut pane = loaded();
        let shut = texts(&mut pane).len();
        pane.click(2);
        assert!(matches!(pane.take_intent(), Some(TurnsIntent::Diff(_))));
        assert!(texts(&mut pane).len() > shut, "{:?}", texts(&mut pane));
        pane.click(4);
        assert!(matches!(pane.take_intent(), Some(TurnsIntent::Edit(_))));
        pane.click(0);
        assert_eq!(pane.take_intent(), None);
    }

    #[test]
    fn left_on_a_file_closes_its_turn_and_puts_the_cursor_on_it() {
        let mut pane = loaded();
        press(&mut pane, &["down", "right", "down", "down", "left"]);

        assert_eq!(selected(&mut pane), [FIRST]);
        assert_eq!(pane.view().len(), 3);
    }

    #[rstest]
    #[case::up_at_the_top(&["up", "up"], NOW)]
    #[case::down_past_the_end(&["down", "down", "down", "j"], FIRST)]
    fn the_cursor_stays_on_a_row(#[case] keys: &[&str], #[case] want: &str) {
        let mut pane = loaded();
        press(&mut pane, keys);

        assert_eq!(selected(&mut pane), [want]);
    }

    #[test]
    fn a_failed_read_keeps_the_last_turns_under_an_error_line() {
        let mut pane = loaded();
        let down = Served(Err(FetchError::Unavailable("socket closed".to_owned())));

        assert!(pane.refresh(&down));

        assert_eq!(
            texts(&mut pane),
            [
                "! Server unavailable: socket closed. Check that the server is running",
                HEADER,
                NOW,
                FIRST
            ]
        );
    }

    #[test]
    fn an_empty_pane_says_so_and_the_shell_keys_pass_through() {
        let mut pane = TurnsPane::new("ws1");
        assert_eq!(texts(&mut pane), ["No turns yet"]);
        assert_eq!(pane.summary(true).text(), "v 0 turns");

        let quit = Key {
            name: "q".to_owned(),
            modifiers: Modifiers::CTRL,
        };
        assert_eq!(pane.key(&quit), KeyOutcome::Ignored);
        assert_eq!(pane.title(), "Turns ws1");
        assert_eq!(pane.view_key(), ViewKey::Turns("ws1".to_owned()));
    }

    #[rstest]
    #[case(850, "850ms")]
    #[case(3500, "3.5s")]
    #[case(125_000, "2m05s")]
    fn a_run_time_reads_in_the_nearest_unit(#[case] ms: u64, #[case] want: &str) {
        assert_eq!(took_text(ms), want);
    }
}
