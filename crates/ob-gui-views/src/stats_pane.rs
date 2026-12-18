//! The stats pane: the findings tables with their rates, the reasons and the idle claims, built for
//! `ob_gui_api::Pane`. Nothing here draws: the shell paints the [`ViewLine`]s.

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::Stats;

use crate::fetch::Fetch;
use crate::key::ViewKey;
use crate::lines::{Span, ViewLine, error_line};
use crate::slot::Slot;
use crate::stats::{Column, StatLine, Which, idle, meter, reasons, table};

const KEY_WIDTH: usize = 20;
const BAR_CELLS: usize = 10;
const TABLES: [(Which, &str); 3] = [
    (Which::Sources, "sources"),
    (Which::Reviewers, "reviewers"),
    (Which::Categories, "categories"),
];
const SORTS: [(Column, &str); 6] = [
    (Column::Key, "key"),
    (Column::Findings, "findings"),
    (Column::Actioned, "actioned"),
    (Column::NotActioned, "not actioned"),
    (Column::Pending, "pending"),
    (Column::Noise, "noise"),
];

/// The review statistics.
#[derive(Debug, Default)]
pub struct StatsPane {
    slot: Slot<Stats>,
    table: usize,
    sort: Option<usize>,
}

impl StatsPane {
    /// An empty pane; nothing shows until the first [`refresh`](Self::refresh).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The view this pane reads, which a `changed` frame names.
    #[must_use]
    pub const fn view_key() -> ViewKey {
        ViewKey::Stats
    }

    /// Reads the statistics again. Returns whether anything to draw changed.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        self.slot.refresh(fetch, &Self::view_key())
    }

    fn which(&self) -> (Which, &'static str) {
        TABLES
            .get(self.table)
            .copied()
            .unwrap_or((Which::Sources, "sources"))
    }

    /// The lines: tab strip, the table, the reasons and the idle claims.
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        let mut out: Vec<ViewLine> = self.slot.error().map(error_line).into_iter().collect();
        let Some(stats) = self.slot.model() else {
            if out.is_empty() {
                out.push(ViewLine::plain("no stats yet", Token::MutedForeground));
            }
            return out;
        };
        let (which, _name) = self.which();
        let sort = self
            .sort
            .and_then(|index| SORTS.get(index))
            .map(|&(column, name)| (column, name));

        out.push(tabs(self.table, sort.map(|(_column, name)| name)));
        out.push(ViewLine::plain(
            format!(
                "{:<KEY_WIDTH$} {:>8} {:>8} {:>8} {:>7} {:>6}  actioned",
                "", "findings", "actioned", "not", "pending", "noise"
            ),
            Token::MutedForeground,
        ));
        // The key reads A to Z; every count reads biggest first.
        let order = sort.map(|(column, _name)| (column, column != Column::Key));
        for row in table(stats, which, order) {
            out.push(stat_line(&row));
        }

        let given = reasons(stats);
        if !given.is_empty() {
            out.push(ViewLine::plain("", Token::Foreground));
            out.push(ViewLine::plain(
                "not actioned because",
                Token::MutedForeground,
            ));
            out.extend(given.iter().map(|row| {
                ViewLine::plain(
                    format!("{:>6}  {}", row.count, clean(&row.reason)),
                    Token::Foreground,
                )
            }));
        }
        let idle_rows = idle(stats);
        if !idle_rows.is_empty() {
            out.push(ViewLine::plain("", Token::Foreground));
            out.push(ViewLine::plain(
                format!("idle {} days or more", stats.idle_days),
                Token::MutedForeground,
            ));
            out.extend(idle_rows.iter().map(|row| {
                ViewLine::plain(
                    format!("{:>6}d  {}", row.idle_days, clean(&row.ws)),
                    Token::Warning,
                )
            }));
        }

        out
    }
}

fn clean(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).collect()
}

fn tabs(active: usize, sort: Option<&str>) -> ViewLine {
    let mut spans: Vec<Span> = TABLES
        .iter()
        .enumerate()
        .map(|(index, (_which, name))| {
            if index == active {
                Span::new(format!("[{name}] "), Token::Accent)
            } else {
                Span::new(format!(" {name}  "), Token::MutedForeground)
            }
        })
        .collect();
    if let Some(name) = sort {
        spans.push(Span::new(
            format!(" sorted by {name}"),
            Token::MutedForeground,
        ));
    }

    ViewLine {
        spans,
        selected: false,
    }
}

fn pct(value: Option<u8>) -> String {
    value.map_or_else(|| "-".to_owned(), |share| format!("{share}%"))
}

fn stat_line(line: &StatLine<'_>) -> ViewLine {
    let row = line.row;
    let key: String = clean(&row.key).chars().take(KEY_WIDTH).collect();
    let filled = meter(row.actioned, row.decided, BAR_CELLS);
    let bar = format!(
        "{}{}",
        "#".repeat(filled),
        ".".repeat(BAR_CELLS.saturating_sub(filled))
    );

    ViewLine {
        spans: vec![
            Span::new(format!("{key:<KEY_WIDTH$} "), Token::Foreground),
            Span::new(
                format!(
                    "{:>8} {:>8} {:>8} {:>7} ",
                    row.findings, row.actioned, row.not_actioned, row.pending
                ),
                Token::MutedForeground,
            ),
            Span::new(format!("{:>6}  ", pct(line.noise_pct)), Token::Warning),
            Span::new(bar, Token::Success),
            Span::new(format!(" {}", pct(line.actioned_pct)), Token::Success),
        ],
        selected: false,
    }
}

impl Pane<Vec<ViewLine>> for StatsPane {
    fn title(&self) -> String {
        "stats".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        match key_name(key).as_str() {
            "tab" => {
                self.table = match self.table.saturating_add(1) {
                    next if next < TABLES.len() => next,
                    _wrapped => 0,
                }
            }
            "s" => {
                self.sort = match self.sort {
                    None => Some(0),
                    Some(index) if index.saturating_add(1) < SORTS.len() => {
                        Some(index.saturating_add(1))
                    }
                    Some(_last) => None,
                };
            }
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

    use crate::fetch::FetchError;

    use super::*;

    fn row(key: &str, findings: u64, actioned: u64, noise: u64, decided: u64) -> String {
        format!(
            r#"{{"key":"{key}","findings":{findings},"actioned":{actioned},"notActioned":{},"pending":{},
            "byReason":{{}},"overlapping":0,"unique":0,"ignored":0,"noise":{noise},"decided":{decided},"uniqueActioned":0}}"#,
            decided.saturating_sub(actioned),
            findings.saturating_sub(decided)
        )
    }

    struct Served(String);

    impl Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.clone())
        }
    }

    fn body() -> String {
        format!(
            r#"{{"at":0,"idleDays":7,"idle":[{{"ws":"old","idleDays":30}}],
            "findings":{{"total":14,"crossSource":0,"sources":[{},{}],
            "reviewers":[{}],"categories":[],
            "reasons":[{{"reason":"dup","n":2}},{{"reason":"noise","n":5}}]}}}}"#,
            row("bot", 10, 2, 6, 8),
            row("panel", 4, 4, 0, 4),
            row("persona", 1, 1, 0, 1)
        )
    }

    fn loaded() -> StatsPane {
        let mut pane = StatsPane::new();
        assert!(pane.refresh(&Served(body())));
        pane
    }

    fn press(pane: &mut StatsPane, name: &str) {
        let key = Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        };
        assert_eq!(pane.key(&key), KeyOutcome::Consumed);
    }

    /// Lines with their runs of spaces squeezed to one, so column widths do not matter.
    fn squeezed(pane: &mut StatsPane) -> Vec<String> {
        pane.view()
            .iter()
            .map(|line| line.text().split_whitespace().collect::<Vec<_>>().join(" "))
            .collect()
    }

    #[test]
    fn the_sources_table_shows_rates_and_bars_then_reasons_and_idle_claims() {
        let mut pane = loaded();

        assert_eq!(
            squeezed(&mut pane),
            [
                "[sources] reviewers categories",
                "findings actioned not pending noise actioned",
                "bot 10 2 6 2 75% ###....... 25%",
                "panel 4 4 0 0 0% ########## 100%",
                "",
                "not actioned because",
                "5 noise",
                "2 dup",
                "",
                "idle 7 days or more",
                "30d old",
            ]
        );
    }

    #[test]
    fn tab_moves_between_tables_and_s_cycles_the_sort_column_then_clears_it() {
        let mut pane = loaded();
        press(&mut pane, "tab");
        assert_eq!(squeezed(&mut pane)[2], "persona 1 1 0 0 0% ########## 100%");

        press(&mut pane, "tab");
        press(&mut pane, "tab");
        press(&mut pane, "s");
        press(&mut pane, "s");
        let lines = squeezed(&mut pane);
        assert_eq!(
            lines[0],
            "[sources] reviewers categories sorted by findings"
        );
        assert_eq!(lines[2].split(' ').next(), Some("bot"));

        for _next in 0..5 {
            press(&mut pane, "s");
        }
        assert_eq!(squeezed(&mut pane)[0], "[sources] reviewers categories");
    }

    #[test]
    fn nothing_read_yet_says_so_and_other_keys_pass_through() {
        let mut pane = StatsPane::new();
        let other = Key {
            name: "x".to_owned(),
            modifiers: Modifiers::NONE,
        };

        assert_eq!(pane.key(&other), KeyOutcome::Ignored);
        assert_eq!(squeezed(&mut pane), ["no stats yet"]);
        assert_eq!(pane.title(), "stats");
    }
}
