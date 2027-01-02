use ob_gui_api::Token;
use ob_proto::gui::Figure;
use ob_proto::gui::Labels;
use ob_proto::gui::perf::{
    Perf, PerfCall, PerfChip, PerfCommand, PerfDenial, PerfError, PerfMarks, PerfSpawnRow,
    PerfTimed,
};

use crate::labels::named;
use crate::lines::ViewLine;
use crate::perf_flow::rate;
use crate::perf_narrow::chip_label;
use crate::perf_overbridge;
use crate::perf_pane::PerfView;
use crate::table::{Cell, Column, Kind, Row, Value};

const fn text(title: &'static str) -> Column {
    Column {
        title,
        kind: Kind::Text,
    }
}

const fn number(title: &'static str) -> Column {
    Column {
        title,
        kind: Kind::Number,
    }
}

const COMMANDS: [Column; 9] = [
    text("Command"),
    text("From"),
    text("Kind"),
    number("Runs"),
    number("Total"),
    number("Mean"),
    number("Worst"),
    number("Context"),
    number("Failed"),
];

const CALLS: [Column; 7] = [
    number("Started"),
    text("Tool"),
    text("Call"),
    text("Workspace"),
    text("Result"),
    number("Took"),
    number("Output"),
];

const DENIALS: [Column; 5] = [
    text("From"),
    text("Rule"),
    number("Count"),
    number("Workspaces"),
    number("Last seen"),
];

const SPAWNS: [Column; 5] = [
    text("Program"),
    text("Command"),
    text("Caller"),
    text("Bucket"),
    number("Per min"),
];

const ROUTES: [Column; 8] = [
    text("Route"),
    number("Runs"),
    number("Failed"),
    number("Total"),
    number("Mean"),
    number("p50"),
    number("p95"),
    number("Worst"),
];

const CLI_COMMANDS: [Column; 8] = [
    text("Command"),
    number("Runs"),
    number("Failed"),
    number("Total"),
    number("Mean"),
    number("p50"),
    number("p95"),
    number("Worst"),
];

const ERRORS: [Column; 5] = [
    text("Component"),
    number("Count"),
    number("Workspaces"),
    number("Last seen"),
    text("Message"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum History {
    Commands,
    Calls,
    Denials,
    Errors,
    Spawns,
    Routes,
    CliCommands,
}

impl History {
    pub(crate) const fn of(view: PerfView) -> Option<Self> {
        match view {
            PerfView::Calls => Some(Self::Calls),
            PerfView::Commands => Some(Self::Commands),
            PerfView::Denials => Some(Self::Denials),
            PerfView::Errors => Some(Self::Errors),
            PerfView::Spawns => Some(Self::Spawns),
            PerfView::Routes => Some(Self::Routes),
            PerfView::CliCommands => Some(Self::CliCommands),
            PerfView::Dashboard
            | PerfView::Sessions
            | PerfView::Usage
            | PerfView::Machine
            | PerfView::Obd
            | PerfView::Trends
            | PerfView::Procs
            | PerfView::Controls
            | PerfView::Picks
            | PerfView::Checks
            | PerfView::CheckRuns
            | PerfView::Stages
            | PerfView::Cycles
            | PerfView::Prs
            | PerfView::Tokens
            | PerfView::Skills
            | PerfView::Reclaimed
            | PerfView::Idle
            | PerfView::QueueHours
            | PerfView::CostTotals
            | PerfView::Findings => None,
        }
    }

    pub(crate) const fn columns(self) -> &'static [Column] {
        match self {
            Self::Commands => &COMMANDS,
            Self::Calls => &CALLS,
            Self::Denials => &DENIALS,
            Self::Errors => &ERRORS,
            Self::Spawns => &SPAWNS,
            Self::Routes => &ROUTES,
            Self::CliCommands => &CLI_COMMANDS,
        }
    }

    pub(crate) const fn empty(self) -> &'static str {
        match self {
            Self::Commands => "No commands in this window",
            Self::Calls => "No calls in this window",
            Self::Denials => "No denials in this window",
            Self::Errors => "No internal errors in this window",
            Self::Spawns => "No spawns recorded yet.",
            Self::Routes => "No requests recorded in this window",
            Self::CliCommands => "No commands recorded in this window",
        }
    }

    /// As [`Self::empty`], but telling an unread call store from one with no commands.
    pub(crate) fn empty_in(self, perf: Option<&Perf>) -> &'static str {
        match (self, perf.and_then(|found| found.overbridge.as_ref())) {
            (Self::CliCommands, Some(found)) if found.commands.is_none() => {
                "The call store is not ready or could not be read"
            }
            _ => self.empty(),
        }
    }

    pub(crate) fn rows(self, perf: &Perf) -> Vec<(Row, PerfMarks)> {
        let now = now(perf);

        match self {
            Self::Commands => perf
                .commands
                .iter()
                .map(|row| (command_row(row), row.marks.clone()))
                .collect(),
            Self::Calls => perf
                .calls
                .iter()
                .map(|row| (call_row(row, now), row.marks.clone()))
                .collect(),
            Self::Denials => perf
                .denials
                .iter()
                .map(|row| (denial_row(row, now), row.marks.clone()))
                .collect(),
            Self::Errors => perf
                .errors
                .iter()
                .map(|row| (error_row(row, now), row.marks.clone()))
                .collect(),
            Self::Spawns => perf
                .spawns
                .iter()
                .flat_map(|found| &found.rows)
                .map(|row| (spawn_row(row), PerfMarks::default()))
                .collect(),
            Self::Routes => timed_rows(perf_overbridge::routes(perf)),
            Self::CliCommands => timed_rows(perf_overbridge::commands(perf)),
        }
    }

    pub(crate) fn detail(self, perf: &Perf, id: &str, labels: &Labels) -> Vec<ViewLine> {
        let now = now(perf);
        let lines = match self {
            Self::Calls => perf
                .calls
                .iter()
                .find(|row| call_id(row) == id)
                .map(|row| call_detail(row, labels)),
            Self::Commands => perf
                .commands
                .iter()
                .find(|row| command_id(row) == id)
                .map(command_detail),
            Self::Denials => perf
                .denials
                .iter()
                .find(|row| denial_id(row) == id)
                .map(|row| denial_detail(row, now)),
            Self::Errors => perf
                .errors
                .iter()
                .find(|row| error_id(row) == id)
                .map(|row| error_detail(row, now)),
            Self::Spawns | Self::Routes | Self::CliCommands => None,
        };

        lines.unwrap_or_default()
    }
}

pub(crate) fn now(perf: &Perf) -> i64 {
    perf.at
        .as_ref()
        .map_or(0, |at| format!("{:.0}", at.get()).parse().unwrap_or(0))
}

fn line(label: &str, what: &str) -> ViewLine {
    let what: String = what
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();

    ViewLine::plain(format!("{label:<8}{what}"), Token::Ink)
}

fn unsigned(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn duration(ms: i64) -> String {
    ob_time::duration::brief(ob_time::SignedDuration::from_millis(ms.max(0)).as_millis_f64())
}

fn tokens(value: i64) -> String {
    let size = value.unsigned_abs();
    let sign = if value < 0 { "-" } else { "+" };

    if size < 1000 {
        format!("{sign}{size}")
    } else if size < 10_000 {
        let tenths = size.saturating_add(50) / 100;
        format!("{sign}{}.{}k", tenths / 10, tenths % 10)
    } else {
        format!("{sign}{}k", size.saturating_add(500) / 1000)
    }
}

pub(crate) fn age(now: i64, then: i64) -> String {
    ob_time::age::SHORT.ms(now.saturating_sub(then))
}

fn name(value: &str) -> Cell {
    let shown: String = value.chars().filter(|ch| !ch.is_control()).collect();

    Cell {
        value: Some(Value::Text(shown.clone())),
        text: shown,
        token: Token::Ink,
        hover: None,
    }
}

fn figure(value: Option<i64>, shown: String, token: Token) -> Cell {
    Cell {
        value: value.map(|value| Value::Number(value.cast_unsigned() ^ (1 << 63))),
        text: shown,
        token,
        hover: None,
    }
}

fn count(value: i64) -> Cell {
    figure(Some(value), value.to_string(), Token::InkMuted)
}

fn time(value: Option<i64>) -> Cell {
    let shown = value.map_or_else(|| "-".to_owned(), duration);

    figure(value, shown, Token::InkMuted)
}

fn how_many(list: &[String]) -> Cell {
    count(i64::try_from(list.len()).unwrap_or(i64::MAX))
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a rate is a small number at or above zero"
)]
fn spawn_row(row: &PerfSpawnRow) -> Row {
    let word = row.word.as_deref().unwrap_or_default();
    let per_min = row.per_min.get();

    Row {
        id: format!(
            "{}\u{1f}{word}\u{1f}{}\u{1f}{}",
            row.program, row.caller, row.bucket
        ),
        cells: vec![
            name(&row.program),
            name(word),
            name(&row.caller),
            name(&row.bucket),
            Cell {
                value: Some(Value::Number((per_min * 100.0).round() as u64)),
                text: rate(per_min),
                token: Token::InkMuted,
                hover: None,
            },
        ],
    }
}

fn timed_rows(rows: &[PerfTimed]) -> Vec<(Row, PerfMarks)> {
    rows.iter()
        .map(|row| (timed_row(row), PerfMarks::default()))
        .collect()
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a time in ms is far below 2^63"
)]
fn timed_row(row: &PerfTimed) -> Row {
    let ms = |value: Figure| time(Some(value.get().round() as i64));
    let percentile = |value: Option<Figure>| value.map_or_else(|| time(None), ms);

    Row {
        id: row.name.clone(),
        cells: vec![
            name(&row.name),
            count(row.count),
            figure(
                Some(row.errors),
                row.errors.to_string(),
                perf_overbridge::failed_token(row.errors),
            ),
            ms(row.total_ms),
            ms(row.avg_ms),
            percentile(row.p50_ms),
            percentile(row.p95_ms),
            ms(row.max_ms),
        ],
    }
}

fn command_id(row: &PerfCommand) -> String {
    format!("{}\u{1f}{}\u{1f}{}", row.source, row.kind, row.label)
}

fn command_row(row: &PerfCommand) -> Row {
    let failed = if row.failed > 0 {
        Token::StatusFailed
    } else {
        Token::InkMuted
    };
    let context = row.mean_context.map_or_else(|| "-".to_owned(), tokens);

    Row {
        id: command_id(row),
        cells: vec![
            name(&row.label),
            name(&row.source),
            name(&row.kind),
            count(row.count),
            time(Some(row.ms)),
            time(row.mean_ms),
            time(Some(row.max_ms)),
            figure(row.mean_context, context, Token::InkMuted),
            figure(Some(row.failed), row.failed.to_string(), failed),
        ],
    }
}

fn command_detail(row: &PerfCommand) -> Vec<ViewLine> {
    let mut out: Vec<ViewLine> = row.fulls.iter().map(|full| line("full", full)).collect();
    if out.is_empty() {
        out.push(line("full", &row.label));
        if row.source == "bash" {
            out.push(line("", "Bash history stores only the leading words"));
        }
    }
    out.push(line("queued", &duration(row.queued_ms)));
    if row.failed > 0 {
        out.push(line(
            "failed",
            &format!("{} of {} runs", row.failed, row.count),
        ));
    }

    out
}

fn size(chars: i64) -> String {
    let chars = unsigned(chars);

    if chars < 1000 {
        format!("{chars}ch")
    } else {
        format!("{}kch", chars.saturating_add(500) / 1000)
    }
}

fn call_id(row: &PerfCall) -> String {
    format!("{}\u{1f}{}", row.ws, row.id)
}

fn call_label(row: &PerfCall) -> &str {
    row.label.as_deref().unwrap_or(&row.tool)
}

const fn call_result(row: &PerfCall) -> (&'static str, Token) {
    if row.failed {
        ("failed", Token::StatusFailed)
    } else if row.ms.is_none() {
        ("running", Token::InkMuted)
    } else if row.retried {
        ("retried", Token::StatusAttention)
    } else {
        ("ok", Token::InkMuted)
    }
}

const fn marked(marked: bool) -> Token {
    if marked {
        Token::StatusAttention
    } else {
        Token::InkMuted
    }
}

fn call_row(row: &PerfCall, now: i64) -> Row {
    let (word, token) = call_result(row);
    let output = row.chars.map_or_else(|| "-".to_owned(), size);
    let took = row.ms.map_or_else(|| "-".to_owned(), duration);

    Row {
        id: call_id(row),
        cells: vec![
            figure(Some(row.at), age(now, row.at), Token::InkMuted),
            name(&row.tool),
            name(call_label(row)),
            name(&row.ws),
            Cell {
                token,
                ..name(word)
            },
            figure(row.ms, took, marked(row.slow)),
            figure(row.chars, output, marked(row.large)),
        ],
    }
}

fn call_detail(row: &PerfCall, labels: &Labels) -> Vec<ViewLine> {
    let flags: Vec<&str> = [
        (row.slow, PerfChip::Slow),
        (row.failed, PerfChip::Failed),
        (row.retried, PerfChip::Retried),
        (row.large, PerfChip::Large),
    ]
    .into_iter()
    .filter_map(|(on, chip)| on.then_some(chip_label(chip)))
    .collect();
    let mut out = vec![
        line("call", call_label(row)),
        line("tool", &row.tool),
        line("in", &named(labels, &row.ws)),
    ];
    if !flags.is_empty() {
        out.push(line("why", &flags.join(", ")));
    }

    out
}

fn denial_id(row: &PerfDenial) -> String {
    format!("{}\u{1f}{}", row.source, row.rule)
}

fn denial_row(row: &PerfDenial, now: i64) -> Row {
    Row {
        id: denial_id(row),
        cells: vec![
            name(&row.source),
            name(&row.rule),
            count(row.count),
            how_many(&row.workspaces),
            figure(Some(row.last_at), age(now, row.last_at), Token::InkMuted),
        ],
    }
}

fn denial_detail(row: &PerfDenial, now: i64) -> Vec<ViewLine> {
    let classes = if row.command_classes.is_empty() {
        String::new()
    } else {
        format!(" ({})", row.command_classes.join(", "))
    };

    vec![
        line("why", &row.reason),
        line(
            "what",
            &format!(
                "{}{classes}, first seen {} ago",
                row.tools.join(", "),
                age(now, row.first_at)
            ),
        ),
        line("in", &row.workspaces.join(", ")),
    ]
}

fn error_id(row: &PerfError) -> String {
    format!(
        "{}\u{1f}{}\u{1f}{}",
        row.component, row.first_at, row.message
    )
}

fn error_row(row: &PerfError, now: i64) -> Row {
    Row {
        id: error_id(row),
        cells: vec![
            name(&row.component),
            count(row.count),
            how_many(&row.workspaces),
            figure(Some(row.last_at), age(now, row.last_at), Token::InkMuted),
            name(&row.message),
        ],
    }
}

fn failed_op(row: &PerfError) -> Option<String> {
    let op = row.op.as_ref()?;
    let cmd = op.cmd.as_deref().filter(|cmd| !cmd.is_empty())?;
    let exit = op
        .exit
        .map_or_else(String::new, |code| format!(" exit {code}"));
    let timeout = if op.timeout == Some(true) {
        " (timeout)"
    } else {
        ""
    };

    Some(format!(
        "{}{exit}{timeout}",
        op.argv.as_deref().unwrap_or(cmd)
    ))
}

fn error_detail(row: &PerfError, now: i64) -> Vec<ViewLine> {
    let fatal = if row.fatal {
        ", took a process down"
    } else {
        ""
    };
    let places = if row.workspaces.is_empty() {
        "No workspace named".to_owned()
    } else {
        row.workspaces.join(", ")
    };
    let mut out = vec![
        line("message", &row.message),
        line(
            "seen",
            &format!(
                "first {} ago, last {} ago{fatal}; build {}",
                age(now, row.first_at),
                age(now, row.last_at),
                row.build.as_deref().unwrap_or("?")
            ),
        ),
        line("in", &places),
    ];
    if let Some(op) = failed_op(row) {
        out.push(line("op", &op));
    }
    let stack = row.stack.as_deref().or(row.frame.as_deref());
    for frame in stack.unwrap_or("None recorded").lines() {
        out.push(line("stack", frame.trim()));
    }

    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::table::TableState;

    const PERF: &str = include_str!("../../../proto/fixtures/gui/gui-perf.full.json");

    fn perf() -> Perf {
        serde_json::from_str(PERF).expect("fixture")
    }

    fn first(list: History) -> (Vec<String>, Vec<String>) {
        let perf = perf();
        let row = list.rows(&perf).into_iter().next().expect("a row").0;
        let cells = row.cells.iter().map(|cell| cell.text.clone()).collect();
        let detail = list.detail(&perf, &row.id, &Labels::default());

        (cells, detail.iter().map(ViewLine::text).collect())
    }

    #[test]
    fn a_command_shows_its_figures_and_its_whole_command_and_queue_wait() {
        let (cells, detail) = first(History::Commands);

        assert_eq!(
            cells,
            [
                "slow run", "check", "test", "2", "50ms", "25ms", "40ms", "+300", "1"
            ]
        );
        assert_eq!(
            detail,
            [
                "full    slow run --quiet",
                "queued  5ms",
                "failed  1 of 2 runs"
            ]
        );
    }

    #[test]
    fn a_denial_shows_the_terminal_views_columns_and_why() {
        let (cells, detail) = first(History::Denials);

        assert_eq!(cells, ["guard", "often", "7", "1", "1s"]);
        assert_eq!(
            detail,
            [
                "why     refused",
                "what    Bash (git), first seen 1s ago",
                "in      alpha"
            ]
        );
    }

    #[test]
    fn an_error_group_shows_the_terminal_views_columns_and_its_stack() {
        let (cells, detail) = first(History::Errors);

        assert_eq!(cells, ["server", "8", "1", "1s", "boom"]);
        assert_eq!(
            detail,
            [
                "message boom",
                "seen    first 1s ago, last 1s ago, took a process down; build abc",
                "in      alpha",
                "op      gh exit 1",
                "stack   at x"
            ]
        );
    }

    #[test]
    fn a_bash_command_says_only_its_leading_words_are_kept() {
        let mut perf = perf();
        for row in &mut perf.commands {
            row.source = "bash".to_owned();
            row.label = "git push".to_owned();
            row.fulls.clear();
        }
        let id = command_id(&perf.commands[0]);

        let said: Vec<String> = History::Commands
            .detail(&perf, &id, &Labels::default())
            .iter()
            .take(2)
            .map(ViewLine::text)
            .collect();

        assert_eq!(
            said,
            [
                "full    git push",
                "        Bash history stores only the leading words"
            ]
        );
    }

    #[test]
    fn context_sorts_runs_that_reclaimed_below_those_that_added_nothing() {
        let mut perf = perf();
        let base = perf.commands[0].clone();
        perf.commands = [("some", -100), ("none", 0), ("most", -5000)]
            .map(|(label, context)| PerfCommand {
                label: label.to_owned(),
                mean_context: Some(context),
                ..base.clone()
            })
            .to_vec();
        let columns = History::Commands.columns();
        let mut state = TableState::default();
        state.sort_by(columns, 7);

        let rows = History::Commands
            .rows(&perf)
            .into_iter()
            .map(|(row, _)| row);
        let shown = state.table(columns, rows.collect());

        assert_eq!(
            shown
                .rows
                .iter()
                .map(|row| row.cells[0].text.as_str())
                .collect::<Vec<_>>(),
            ["none", "some", "most"]
        );
    }

    #[test]
    fn durations_and_token_counts_read_as_the_terminal_writes_them() {
        let durations = [
            (25, "25ms"),
            (1_500, "1.5s"),
            (42_000, "42s"),
            (65_000, "1m05s"),
            (3_720_000, "1h02m"),
        ];
        for (ms, expect) in durations {
            assert_eq!(duration(ms), expect);
        }
        let counts = [(300, "+300"), (-1_500, "-1.5k"), (42_000, "+42k")];
        for (value, expect) in counts {
            assert_eq!(tokens(value), expect);
        }
    }
}
