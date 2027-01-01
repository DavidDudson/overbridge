use ob_gui_api::Token;
use ob_proto::gui::perf::{Perf, PerfHour, PerfPick, PerfPr, PerfSkill, PerfStage, PerfWorkspace};
use ob_proto::gui::{Figure, WorkspaceCost};
use ob_units::{Count, Measure, ShortCount};

use crate::cost_words;
use crate::perf_controls;
use crate::perf_dashboard::stage_label;
use crate::perf_fmt::{ago, usd};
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

const TOKENS: [Column; 11] = [
    text("Workspace"),
    number("Real tokens"),
    number("Input"),
    number("Output"),
    number("Thinking"),
    number("Cache write"),
    number("Cache read"),
    number("Cache hits"),
    number("Cost"),
    number("Compactions"),
    number("Subagent runs"),
];

const SKILLS: [Column; 7] = [
    text("Skill"),
    number("Uses"),
    number("Time"),
    number("Turns"),
    number("Real tokens"),
    number("Cache tokens"),
    number("Cost"),
];

const STAGES: [Column; 11] = [
    text("Stage"),
    number("Wall"),
    number("Entries"),
    number("Turns"),
    number("In turns"),
    number("Real tokens"),
    number("Cache tokens"),
    number("Cost"),
    number("Checks"),
    number("Failed"),
    number("Waiting on others"),
];

const CYCLES: [Column; 6] = [
    text("Workspace"),
    text("Items"),
    number("Total"),
    number("To first commit"),
    number("To PR"),
    number("To merge"),
];

const PRS: [Column; 14] = [
    text("PR"),
    text("Workspace"),
    text("State"),
    number("Turns"),
    number("Cost"),
    number("Runs"),
    number("Reruns"),
    number("Loops"),
    number("Commits after open"),
    number("Open\u{2192}green"),
    number("Green\u{2192}merge"),
    number("Open\u{2192}merge"),
    number("Review wait"),
    number("Review resolve"),
];

const RECLAIMED: [Column; 7] = [
    text("Workspace"),
    number("Reclaims"),
    number("CPU"),
    number("Memory"),
    number("Asleep"),
    number("Reniced"),
    text("Last"),
];

const PICKS: [Column; 8] = [
    text("Skill"),
    number("Rate"),
    number("Picked"),
    number("Other option"),
    number("Own text"),
    number("With a note"),
    number("Unmarked"),
    number("Multi-select"),
];

const IDLE: [Column; 3] = [text("Workspace"), number("Idle days"), number("Last turn")];

const COST_TOTALS: [Column; 7] = [
    text("Workspace"),
    number("CI est."),
    number("Token cost"),
    number("Cost"),
    number("CI time"),
    number("Agent time"),
    number("Time"),
];

const QUEUE_HOURS: [Column; 7] = [
    text("Hour"),
    number("Queued"),
    number("Runs"),
    number("Waited"),
    number("Deepest"),
    number("At cap"),
    number("At gate"),
];

/// The tables behind the dashboard cards that no other view lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cards {
    Tokens,
    Skills,
    Stages,
    Cycles,
    Prs,
    Reclaimed,
    Idle,
    QueueHours,
    Controls,
    Picks,
    CostTotals,
}

impl Cards {
    pub(crate) const fn of(view: PerfView) -> Option<Self> {
        match view {
            PerfView::Tokens => Some(Self::Tokens),
            PerfView::Skills => Some(Self::Skills),
            PerfView::Stages => Some(Self::Stages),
            PerfView::Cycles => Some(Self::Cycles),
            PerfView::Prs => Some(Self::Prs),
            PerfView::Reclaimed => Some(Self::Reclaimed),
            PerfView::Idle => Some(Self::Idle),
            PerfView::QueueHours => Some(Self::QueueHours),
            PerfView::Controls => Some(Self::Controls),
            PerfView::Picks => Some(Self::Picks),
            PerfView::CostTotals => Some(Self::CostTotals),
            PerfView::Dashboard
            | PerfView::Sessions
            | PerfView::Usage
            | PerfView::Machine
            | PerfView::Spawns
            | PerfView::Obd
            | PerfView::Routes
            | PerfView::CliCommands
            | PerfView::Trends
            | PerfView::Procs
            | PerfView::Checks
            | PerfView::CheckRuns
            | PerfView::Commands
            | PerfView::Calls
            | PerfView::Denials
            | PerfView::Errors
            | PerfView::Findings => None,
        }
    }

    pub(crate) const fn columns(self) -> &'static [Column] {
        match self {
            Self::Tokens => &TOKENS,
            Self::Skills => &SKILLS,
            Self::Stages => &STAGES,
            Self::Cycles => &CYCLES,
            Self::Prs => &PRS,
            Self::Reclaimed => &RECLAIMED,
            Self::Idle => &IDLE,
            Self::QueueHours => &QUEUE_HOURS,
            Self::Controls => &perf_controls::COLUMNS,
            Self::Picks => &PICKS,
            Self::CostTotals => &COST_TOTALS,
        }
    }

    pub(crate) const fn empty(self) -> &'static str {
        match self {
            Self::Tokens => "No tokens recorded in this window",
            Self::Skills => "No skills used in this window",
            Self::Stages => "No lifecycle stages in this window",
            Self::Cycles => "No finished items in this window",
            Self::Prs => "No PRs in this window",
            Self::Reclaimed => "Nothing reclaimed in this window",
            Self::Idle => "No idle claims",
            Self::QueueHours => "No check runs in this window",
            Self::Controls => "Click counts are unavailable",
            Self::Picks => "No answered questions in this window",
            Self::CostTotals => "No cost or time recorded in this window",
        }
    }

    pub(crate) fn rows(self, perf: &Perf) -> Vec<Row> {
        let found = &perf.dashboard;

        match self {
            Self::Tokens => perf.workspaces.iter().map(tokens_row).collect(),
            Self::Skills => skill_rows(perf),
            Self::Stages => found.stages.iter().map(stage_row).collect(),
            Self::Cycles => found
                .cycles
                .iter()
                .map(|row| {
                    let items = clean(&row.items.join(", "));
                    keyed(
                        &row.ws,
                        vec![
                            name(&row.ws),
                            name(&items),
                            maybe_span(row.total_ms),
                            maybe_span(row.to_first_commit_ms),
                            maybe_span(row.to_pr_ms),
                            maybe_span(row.to_merge_ms),
                        ],
                    )
                })
                .collect(),
            Self::Prs => found.prs.iter().map(pr_row).collect(),
            Self::Reclaimed => found
                .reclaims
                .iter()
                .map(|row| {
                    keyed(
                        &row.ws,
                        vec![
                            name(&row.ws),
                            count(row.count),
                            count(row.cpu),
                            count(row.memory),
                            span(row.slept_ms),
                            count(row.reniced),
                            name(&row.last),
                        ],
                    )
                })
                .collect(),
            Self::Idle => {
                let at = perf.at.map_or(0.0, Figure::get);
                found
                    .idle
                    .iter()
                    .map(|row| {
                        let last = row
                            .last_turn_at
                            .map_or_else(unknown, |last| cell(whole(last), ago(at - last.get())));
                        keyed(&row.ws, vec![name(&row.ws), count(row.idle_days), last])
                    })
                    .collect()
            }
            Self::QueueHours => found.pressure.hours.iter().map(hour_row).collect(),
            Self::Controls => perf_controls::rows(perf),
            Self::Picks => perf
                .picks
                .iter()
                .flat_map(|found| std::iter::once(&found.total).chain(&found.skills))
                .map(pick_row)
                .collect(),
            Self::CostTotals => perf
                .cost_totals
                .iter()
                .flat_map(|found| &found.rows)
                .map(cost_row)
                .collect(),
        }
    }
}

fn clean(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).collect()
}

fn whole(figure: Figure) -> u64 {
    u64::from(Measure::from(figure.get()).nearest())
}

fn keyed(id: &str, cells: Vec<Cell>) -> Row {
    Row {
        id: clean(id),
        cells,
    }
}

fn name(text: &str) -> Cell {
    let text = clean(text);

    Cell {
        value: Some(Value::Text(text.clone())),
        text,
        token: Token::Ink,
        hover: None,
    }
}

const fn cell(value: u64, text: String) -> Cell {
    Cell {
        value: Some(Value::Number(value)),
        text,
        token: Token::InkMuted,
        hover: None,
    }
}

fn unknown() -> Cell {
    Cell {
        value: None,
        text: "-".to_owned(),
        token: Token::InkMuted,
        hover: None,
    }
}

fn counted(value: u64) -> Cell {
    cell(value, ShortCount::from(Count::from(value)).to_string())
}

fn count(figure: Figure) -> Cell {
    counted(whole(figure))
}

fn span(figure: Figure) -> Cell {
    let value = whole(figure);
    cell(value, ob_time::duration::brief_millis(value))
}

fn maybe_count(figure: Option<Figure>) -> Cell {
    figure.map_or_else(unknown, count)
}

fn maybe_span(figure: Option<Figure>) -> Cell {
    figure.map_or_else(unknown, span)
}

fn real(value: Option<f64>) -> Cell {
    maybe_count(value.map(Figure::from))
}

/// Money sorts by ten-thousandths of a dollar.
fn money(value: Option<f64>) -> Cell {
    value.map_or_else(unknown, |value| {
        cell(whole(Figure::from(value * 10_000.0)), usd(value))
    })
}

/// A figure that sorts by `sorted` and reads as the shared words say it.
fn worded(sorted: Option<u64>, text: String, partial: bool) -> Cell {
    let text = if partial && sorted.is_some() {
        format!("{text} (partial)")
    } else {
        text
    };

    Cell {
        value: sorted.map(Value::Number),
        text,
        token: Token::InkMuted,
        hover: None,
    }
}

fn cost_row(row: &WorkspaceCost) -> Row {
    let found = &row.cost;
    let dollars = |value: Option<&Figure>, unpriced: bool, partial: bool| {
        let sorted = value.map(|value| whole(Figure::from(value.get() * 10_000.0)));

        worded(sorted, cost_words::money(value, unpriced), partial)
    };
    let took = |value: Option<&Figure>, partial: bool| {
        let sorted = value.map(|value| whole(*value));

        worded(sorted, cost_words::time(value), partial)
    };

    keyed(
        &row.ws,
        vec![
            name(&row.ws),
            dollars(found.ci_usd.as_ref(), found.ci_unpriced, false),
            dollars(found.token_usd.as_ref(), found.token_unpriced, false),
            dollars(
                found.usd.as_ref(),
                found.ci_unpriced || found.token_unpriced,
                found.cost_partial,
            ),
            took(found.ci_ms.as_ref(), false),
            took(found.agent_ms.as_ref(), false),
            took(found.ms.as_ref(), found.time_partial),
        ],
    )
}

fn tokens_row(row: &PerfWorkspace) -> Row {
    let summary = &row.summary;
    let tokens = &summary.tokens;
    let measured = tokens.calls.get() > 0.0;
    let known = |figure: Figure| if measured { count(figure) } else { unknown() };
    let hit = tokens
        .hit_pct
        .filter(|_| measured)
        .map_or_else(unknown, |pct| {
            let tenths = u64::from(Measure::from(pct.get()).tenths());
            cell(tenths, format!("{:.1}%", pct.get()))
        });
    let cost = (summary.cost.priced.get() > 0.0).then(|| summary.cost.usd.get());

    keyed(
        &row.ws,
        vec![
            name(&row.ws),
            real(measured.then(|| tokens.input.get() + tokens.output.get())),
            known(tokens.input),
            known(tokens.output),
            known(tokens.thinking),
            known(tokens.cache_create),
            known(tokens.cache_read),
            hit,
            money(cost),
            maybe_count(summary.compaction.as_ref().map(|found| found.count)),
            maybe_count(summary.subagents.as_ref().map(|found| found.count)),
        ],
    )
}

fn skill_rows(perf: &Perf) -> Vec<Row> {
    let summary = &perf.dashboard.summary;
    let used = summary.skills.iter().map(|row| row.name.as_str());
    let spent = summary.skill_tokens.iter().map(|row| row.name.as_str());
    let names: std::collections::BTreeSet<&str> = used.chain(spent).collect();

    names
        .into_iter()
        .map(|skill| {
            let used = summary.skills.iter().find(|row| row.name == skill);
            let spent = summary.skill_tokens.iter().find(|row| row.name == skill);

            keyed(
                skill,
                vec![
                    name(skill),
                    maybe_count(used.map(|row| row.count)),
                    maybe_span(used.map(|row| row.ms)),
                    maybe_count(spent.map(|row| row.turns)),
                    real(spent.and_then(PerfSkill::real_tokens)),
                    maybe_count(spent.and_then(|row| row.cache_tokens)),
                    money(spent.and_then(|row| row.usd).map(Figure::get)),
                ],
            )
        })
        .collect()
}

fn pick_row(row: &PerfPick) -> Row {
    let number = |value: i64| counted(u64::try_from(value).unwrap_or_default());
    let rate = row.rate.map_or_else(unknown, |rate| {
        let value = u64::try_from(rate).unwrap_or_default();
        cell(value, format!("{value}%"))
    });

    keyed(
        &row.skill,
        vec![
            name(&row.skill),
            rate,
            number(row.recommended),
            number(row.other),
            number(row.custom),
            number(row.noted),
            number(row.unmarked),
            number(row.multi),
        ],
    )
}

fn stage_row(row: &PerfStage) -> Row {
    let cost = row.cost_usd.get() + row.subagent_cost_usd.get();

    keyed(
        &row.stage,
        vec![
            name(stage_label(&row.stage)),
            span(row.wall_ms),
            count(row.entries),
            count(row.turns),
            span(row.turn_ms),
            real(row.real_tokens()),
            real(row.cache_tokens()),
            money((cost > 0.0).then_some(cost)),
            count(row.checks),
            count(row.check_failures),
            span(row.external_wait_ms),
        ],
    )
}

fn pr_row(row: &PerfPr) -> Row {
    let pr = format!("{}#{}", row.repo, whole(row.number));

    keyed(
        &format!("{pr} {}", row.ws),
        vec![
            name(&pr),
            name(&row.ws),
            name(&row.state),
            count(row.turns),
            money(row.cost_usd.map(Figure::get)),
            count(row.check_runs),
            count(row.check_reruns),
            maybe_count(row.loops),
            maybe_count(row.commits_after_open),
            maybe_span(row.open_to_green_ms),
            maybe_span(row.green_to_merge_ms),
            maybe_span(row.open_to_merge_ms),
            maybe_span(row.review_wait_ms),
            maybe_span(row.review_resolve_ms),
        ],
    )
}

fn hour_row(row: &PerfHour) -> Row {
    let hour = format!("{:02}h", whole(row.hour));

    keyed(
        &hour,
        vec![
            name(&hour),
            span(row.queued_ms),
            count(row.runs),
            count(row.waited),
            count(row.max_depth),
            span(row.cap_ms),
            span(row.gate_ms),
        ],
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_workspace_row_says_what_was_not_recorded_and_what_is_partial() {
        let row: WorkspaceCost = serde_json::from_str(
            r#"{"ws":"a","cost":{"tokenUsd":3.0,"usd":3.0,"costPartial":true}}"#,
        )
        .expect("row");

        let cells = cost_row(&row).cells;

        assert_eq!(
            cells
                .iter()
                .map(|cell| cell.text.as_str())
                .collect::<Vec<_>>(),
            [
                "a",
                "not recorded",
                "$3.00",
                "$3.00 (partial)",
                "not recorded",
                "not recorded",
                "not recorded"
            ]
        );
    }
}
