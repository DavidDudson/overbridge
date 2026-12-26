use ob_gui_api::Token;
use ob_proto::gui::perf::{Perf, PerfCall, PerfCommand, PerfDenial, PerfError};
use ob_units::{Millis, ShortAge};

use crate::lines::ViewLine;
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

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CallFilter {
    #[default]
    All,
    Slow,
    Failed,
    Retried,
    Large,
}

impl CallFilter {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Slow,
        Self::Failed,
        Self::Retried,
        Self::Large,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Slow => "Slow",
            Self::Failed => "Failed",
            Self::Retried => "Retried",
            Self::Large => "Large",
        }
    }

    pub(crate) fn next(self) -> Self {
        Self::ALL
            .into_iter()
            .skip_while(|filter| *filter != self)
            .nth(1)
            .unwrap_or_default()
    }

    const fn keeps(self, call: &PerfCall) -> bool {
        match self {
            Self::All => true,
            Self::Slow => call.slow,
            Self::Failed => call.failed,
            Self::Retried => call.retried,
            Self::Large => call.large,
        }
    }
}

const DENIALS: [Column; 5] = [
    text("From"),
    text("Rule"),
    number("Count"),
    number("Workspaces"),
    number("Last seen"),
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
    Calls(CallFilter),
    Denials,
    Errors,
}

impl History {
    pub(crate) const fn of(view: PerfView, calls: CallFilter) -> Option<Self> {
        match view {
            PerfView::Calls => Some(Self::Calls(calls)),
            PerfView::Commands => Some(Self::Commands),
            PerfView::Denials => Some(Self::Denials),
            PerfView::Errors => Some(Self::Errors),
            PerfView::Dashboard
            | PerfView::Sessions
            | PerfView::Usage
            | PerfView::Machine
            | PerfView::Procs
            | PerfView::Checks
            | PerfView::CheckRuns
            | PerfView::Findings => None,
        }
    }

    pub(crate) const fn columns(self) -> &'static [Column] {
        match self {
            Self::Commands => &COMMANDS,
            Self::Calls(_) => &CALLS,
            Self::Denials => &DENIALS,
            Self::Errors => &ERRORS,
        }
    }

    pub(crate) const fn empty(self) -> &'static str {
        match self {
            Self::Commands => "No commands in this window",
            Self::Calls(CallFilter::All) => "No calls in this window",
            Self::Calls(_) => "No calls match this filter",
            Self::Denials => "No denials in this window",
            Self::Errors => "No internal errors in this window",
        }
    }

    pub(crate) fn rows(self, perf: &Perf) -> Vec<Row> {
        let now = now(perf);

        match self {
            Self::Commands => perf.commands.iter().map(command_row).collect(),
            Self::Calls(filter) => perf
                .calls
                .iter()
                .filter(|row| filter.keeps(row))
                .map(|row| call_row(row, now))
                .collect(),
            Self::Denials => perf
                .denials
                .iter()
                .map(|row| denial_row(row, now))
                .collect(),
            Self::Errors => perf.errors.iter().map(|row| error_row(row, now)).collect(),
        }
    }

    pub(crate) fn detail(self, perf: &Perf, id: &str) -> Vec<ViewLine> {
        let now = now(perf);
        let lines = match self {
            Self::Calls(_) => perf
                .calls
                .iter()
                .find(|row| call_id(row) == id)
                .map(call_detail),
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
    let ms = unsigned(ms);
    let seconds = ms.saturating_add(500) / 1000;

    if ms < 1000 {
        format!("{ms}ms")
    } else if ms < 10_000 {
        let tenths = ms.saturating_add(50) / 100;
        format!("{}.{}s", tenths / 10, tenths % 10)
    } else if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m{:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{}h{:02}m", seconds / 3600, seconds % 3600 / 60)
    }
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
    let ms = unsigned(now.saturating_sub(then));

    ShortAge::from(Millis::from(ms)).to_string()
}

fn name(value: &str) -> Cell {
    let shown: String = value.chars().filter(|ch| !ch.is_control()).collect();

    Cell {
        value: Some(Value::Text(shown.clone())),
        text: shown,
        token: Token::Ink,
    }
}

fn figure(value: Option<i64>, shown: String, token: Token) -> Cell {
    Cell {
        value: value.map(|value| Value::Number(value.cast_unsigned() ^ (1 << 63))),
        text: shown,
        token,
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

fn call_detail(row: &PerfCall) -> Vec<ViewLine> {
    let flags: Vec<&str> = CallFilter::ALL
        .into_iter()
        .filter(|filter| *filter != CallFilter::All && filter.keeps(row))
        .map(CallFilter::label)
        .collect();
    let mut out = vec![
        line("call", call_label(row)),
        line("tool", &row.tool),
        line("in", &row.ws),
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
        let row = list.rows(&perf).into_iter().next().expect("a row");
        let cells = row.cells.iter().map(|cell| cell.text.clone()).collect();
        let detail = list.detail(&perf, &row.id);

        (cells, detail.iter().map(ViewLine::text).collect())
    }

    #[rstest::rstest]
    #[case(CallFilter::All, &["cargo test", "Read"])]
    #[case(CallFilter::Slow, &["cargo test"])]
    #[case(CallFilter::Failed, &["cargo test"])]
    #[case(CallFilter::Retried, &["Read"])]
    #[case(CallFilter::Large, &["cargo test"])]
    fn calls_keep_their_order_under_each_filter(
        #[case] filter: CallFilter,
        #[case] shown: &[&str],
    ) {
        let calls: Vec<String> = History::Calls(filter)
            .rows(&perf())
            .iter()
            .map(|row| row.cells[2].text.clone())
            .collect();

        assert_eq!(calls, shown);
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
            .detail(&perf, &id)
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

        let shown = state.table(columns, History::Commands.rows(&perf));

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
