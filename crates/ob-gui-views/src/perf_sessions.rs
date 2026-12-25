use ob_gui_api::Token;
use ob_proto::gui::Figure;
use ob_proto::gui::perf::{Perf, PerfRepo, PerfWorkspace};
use ob_units::{Count, Millis, count_text, nearest, share_text, span_text, tenths};

use crate::table::{Cell, Column, Kind, Row, Value};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SessionsBy {
    #[default]
    Workspace,
    Repo,
}

impl SessionsBy {
    pub const ALL: [Self; 2] = [Self::Workspace, Self::Repo];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Workspace => "By workspace",
            Self::Repo => "By repo",
        }
    }

    #[must_use]
    pub const fn other(self) -> Self {
        match self {
            Self::Workspace => Self::Repo,
            Self::Repo => Self::Workspace,
        }
    }

    pub(crate) const fn columns(self) -> &'static [Column] {
        match self {
            Self::Workspace => &WORKSPACE_COLUMNS,
            Self::Repo => &REPO_COLUMNS,
        }
    }

    pub(crate) fn rows(self, perf: &Perf) -> Vec<Row> {
        match self {
            Self::Workspace => perf.workspaces.iter().map(workspace_row).collect(),
            Self::Repo => perf.repos.iter().map(repo_row).collect(),
        }
    }

    pub(crate) const fn empty(self) -> &'static str {
        match self {
            Self::Workspace => "no history yet. It fills as Claude and checks run",
            Self::Repo => "no check runs yet. They fill as `overbridge check` runs",
        }
    }
}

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

const WORKSPACE_COLUMNS: [Column; 14] = [
    text("Workspace"),
    number("Sessions"),
    number("Model"),
    number("Tools"),
    number("Blocked on you"),
    number("Idle"),
    number("Tokens"),
    number("Cache hits"),
    number("Context"),
    number("Turns"),
    number("In turns"),
    number("Checks"),
    number("Check time"),
    number("Peak context"),
];

const REPO_COLUMNS: [Column; 6] = [
    text("Repo"),
    number("Runs"),
    number("Run time"),
    number("Queued"),
    number("Failed"),
    text("Slowest group"),
];

const fn whole(figure: Figure) -> u64 {
    nearest(figure.get())
}

fn clean(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).collect()
}

fn name(text: &str) -> Cell {
    Cell {
        value: Some(Value::Text(text.to_owned())),
        text: text.to_owned(),
        token: Token::Ink,
    }
}

const fn cell(value: u64, text: String) -> Cell {
    Cell {
        value: Some(Value::Number(value)),
        text,
        token: Token::InkMuted,
    }
}

fn count(figure: Figure) -> Cell {
    let value = whole(figure);
    cell(value, count_text(Count::from(value)))
}

fn span(figure: Figure) -> Cell {
    let value = whole(figure);
    cell(value, span_text(Millis::from(value)))
}

fn unknown() -> Cell {
    Cell {
        value: None,
        text: "-".to_owned(),
        token: Token::InkMuted,
    }
}

fn workspace_row(row: &PerfWorkspace) -> Row {
    let summary = &row.summary;
    let tokens = &summary.tokens;
    let measured = whole(tokens.calls) > 0;
    let known = |figure: Figure| if measured { count(figure) } else { unknown() };
    let total = [
        tokens.input,
        tokens.output,
        tokens.cache_create,
        tokens.cache_read,
    ]
    .into_iter()
    .fold(0_u64, |sum, part| sum.saturating_add(whole(part)));
    let hit = tokens
        .hit_pct
        .filter(|_| measured)
        .map_or_else(unknown, |pct| {
            cell(tenths(pct.get()), format!("{:.1}%", pct.get()))
        });
    let ws = clean(&row.ws);

    Row {
        cells: vec![
            name(&ws),
            count(summary.sessions),
            span(summary.model_ms),
            span(summary.tool_ms),
            span(summary.blocked_ms),
            span(summary.idle_ms),
            if measured {
                cell(total, count_text(Count::from(total)))
            } else {
                unknown()
            },
            hit,
            known(tokens.mean_context),
            count(summary.turns),
            span(summary.turn_ms),
            count(summary.check_runs),
            span(summary.check_ms),
            known(tokens.peak_context),
        ],
        id: ws,
    }
}

fn repo_row(row: &PerfRepo) -> Row {
    let repo = clean(&row.repo);
    let slowest = row.groups.first().map_or_else(unknown, |group| {
        let share = share_text(
            Millis::from(whole(group.ms)),
            Millis::from(whole(row.ms)),
        );
        name(&format!("{} {share}", clean(&group.name)))
    });

    Row {
        cells: vec![
            name(&repo),
            count(row.count),
            span(row.ms),
            span(row.queued_ms),
            count(row.failed),
            slowest,
        ],
        id: repo,
    }
}
