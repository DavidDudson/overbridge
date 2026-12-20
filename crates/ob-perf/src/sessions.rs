//! The sessions view (one row per workspace) and the repos view (one row per repo): the table, and for the selected row the detail lines under it (`src/perf-run.ts`).

use std::collections::BTreeMap;

use ob_history::num::{js_str, to_fixed};
use ob_table::{Cell, Column, Kind, SortState, locale_cmp, mark_cell, sort_rows, sort_title};
use ob_termtext::{Color, box_bottom, box_row, box_top, colorize, dim, fit, plural};
use serde::Deserialize;

use crate::dash_rows::{StageTally, stage_label};
use crate::dashboard::{Summary, cost_label};
use crate::fmt::{duration, format_tokens, pct};
use crate::frame::{ListCursor, VIEW_CHROME, ViewFrame, filler_rows, footer_row, selectable_rows};
use crate::text::{head, pad_end, pad_start};

/// Rows of the sessions view's frame besides its table: the repos view's chrome and three more detail rows.
pub const SESSIONS_CHROME: usize = VIEW_CHROME + 3;

/// One workspace's folded history of the window.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct WorkspaceSummary {
    pub ws: String,
    pub summary: Summary,
    pub stages: Vec<StageTally>,
}

/// Check runs of one group of a repo, with the commands that ran.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RepoGroup {
    pub count: f64,
    pub ms: f64,
    pub failed: f64,
    pub queued_ms: f64,
    pub fulls: Vec<String>,
}

/// One repo's check runs from every workspace.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RepoSummary {
    pub repo: String,
    pub count: f64,
    pub ms: f64,
    pub queued_ms: f64,
    pub failed: f64,
    pub groups: BTreeMap<String, RepoGroup>,
}

const fn column<T>(id: &'static str, kind: Kind, value: fn(&T) -> Option<Cell>) -> Column<T> {
    Column {
        id,
        label: id,
        kind,
        starts_asc: false,
        value,
    }
}

fn check_totals(summary: &Summary) -> (f64, f64) {
    summary
        .checks
        .values()
        .fold((0.0, 0.0), |(count, ms), tally| {
            (count + tally.count, ms + tally.ms)
        })
}

/// The workspace rows' columns.
pub const WORKSPACE_COLUMNS: [Column<WorkspaceSummary>; 9] = [
    column("workspace", Kind::Text, |row| {
        Some(Cell::Text(row.ws.clone()))
    }),
    column("turns", Kind::Number, |row| {
        Some(Cell::Float(row.summary.turns))
    }),
    column("in turns", Kind::Number, |row| {
        Some(Cell::Float(row.summary.turn_ms))
    }),
    column("model", Kind::Number, |row| {
        Some(Cell::Float(row.summary.model_ms))
    }),
    column("tools", Kind::Number, |row| {
        Some(Cell::Float(row.summary.tool_ms))
    }),
    column("block", Kind::Number, |row| {
        Some(Cell::Float(row.summary.blocked_ms))
    }),
    column("idle", Kind::Number, |row| {
        Some(Cell::Float(row.summary.idle_ms))
    }),
    column("checks", Kind::Number, |row| {
        Some(Cell::Float(check_totals(&row.summary).0))
    }),
    column("check time", Kind::Number, |row| {
        Some(Cell::Float(check_totals(&row.summary).1))
    }),
];

/// The repo rows' columns.
pub const REPO_COLUMNS: [Column<RepoSummary>; 5] = [
    column("repo", Kind::Text, |row| Some(Cell::Text(row.repo.clone()))),
    column("runs", Kind::Number, |row| Some(Cell::Float(row.count))),
    column("run time", Kind::Number, |row| Some(Cell::Float(row.ms))),
    column("queued", Kind::Number, |row| {
        Some(Cell::Float(row.queued_ms))
    }),
    column("failed", Kind::Number, |row| Some(Cell::Float(row.failed))),
];

/// The sort the sessions view starts in: most time in turns first.
pub const WORKSPACE_DEFAULT: SortState = SortState {
    column: "in turns",
    desc: true,
};

/// The sort the repos view starts in: most run time first.
pub const REPO_DEFAULT: SortState = SortState {
    column: "run time",
    desc: true,
};

/// Workspaces with the most time first (turns, idle and checks); then by name; ordered by `sort` on top.
#[must_use]
pub fn list_sessions(rows: &[WorkspaceSummary], sort: Option<SortState>) -> Vec<WorkspaceSummary> {
    let total = |row: &WorkspaceSummary| {
        row.summary.turn_ms + row.summary.idle_ms + check_totals(&row.summary).1
    };
    let mut base = rows.to_vec();

    base.sort_by(|first, second| {
        total(second)
            .total_cmp(&total(first))
            .then_with(|| locale_cmp(&first.ws, &second.ws))
    });

    sort_rows(&base, &WORKSPACE_COLUMNS, sort)
}

/// Repos with the most check time first, then by name; ordered by `sort` on top.
#[must_use]
pub fn list_repos(rows: &[RepoSummary], sort: Option<SortState>) -> Vec<RepoSummary> {
    let mut base = rows.to_vec();

    base.sort_by(|first, second| {
        second
            .ms
            .total_cmp(&first.ms)
            .then_with(|| locale_cmp(&first.repo, &second.repo))
    });

    sort_rows(&base, &REPO_COLUMNS, sort)
}

fn split(part: f64, whole: f64) -> String {
    pad_start(&pct(part, whole), 6)
}

fn workspace_line(row: &WorkspaceSummary) -> String {
    let summary = &row.summary;
    let active = summary.model_ms + summary.tool_ms + summary.blocked_ms + summary.idle_ms;
    let (count, ms) = check_totals(summary);

    format!(
        "{} {} {}  {} {} {} {}  {} {}",
        pad_end(&head(&row.ws, 22), 22),
        pad_start(&js_str(summary.turns), 5),
        pad_start(&duration(summary.turn_ms), 8),
        split(summary.model_ms, active),
        split(summary.tool_ms, active),
        split(summary.blocked_ms, active),
        split(summary.idle_ms, active),
        pad_start(&js_str(count), 6),
        pad_start(&duration(ms), 10),
    )
}

fn failed_note(failed: f64) -> String {
    if failed > 0.0 {
        colorize(&format!(" ({} failed)", js_str(failed)), Color::Red)
    } else {
        String::new()
    }
}

fn tools_line(summary: &Summary) -> String {
    let mut tools: Vec<_> = summary.tools.iter().collect();

    tools.sort_by(|(_, first), (_, second)| second.ms.total_cmp(&first.ms));

    let shown: Vec<String> = tools
        .into_iter()
        .take(4)
        .map(|(name, tally)| format!("{name} {}× {}", js_str(tally.count), duration(tally.ms)))
        .collect();

    if shown.is_empty() {
        String::new()
    } else {
        format!("tools   {}", shown.join("   "))
    }
}

fn check_groups_line(summary: &Summary) -> String {
    let mut groups: Vec<_> = summary.groups.iter().collect();

    groups.sort_by(|(first_name, first), (second_name, second)| {
        second
            .ms
            .total_cmp(&first.ms)
            .then_with(|| locale_cmp(first_name, second_name))
    });

    let check_ms = check_totals(summary).1;
    let shown: Vec<String> = groups
        .into_iter()
        .map(|(name, group)| {
            format!(
                "{name} {}× {} {}{}",
                js_str(group.count),
                duration(group.ms),
                pct(group.ms, check_ms),
                failed_note(group.failed)
            )
        })
        .collect();

    if shown.is_empty() {
        String::new()
    } else {
        format!("checks  {}", shown.join("   "))
    }
}

fn waits_line(summary: &Summary) -> String {
    let blocked = format!(
        "blocked {} (permission {} {}×, questions {} {}×)",
        duration(summary.blocked_ms),
        duration(summary.permission_ms),
        js_str(summary.permissions),
        duration(summary.question_ms),
        js_str(summary.questions),
    );
    let away = if summary.away_ms > 0.0 {
        format!("  away {} (over 30m, not idle)", duration(summary.away_ms))
    } else {
        String::new()
    };
    let per_turn = if summary.turns > 0.0 {
        to_fixed(summary.tool_calls / summary.turns, 1)
    } else {
        "0".to_owned()
    };

    format!(
        "waits   {blocked}  idle {}{away}  {per_turn} calls/turn",
        duration(summary.idle_ms)
    )
}

fn tokens_line(summary: &Summary) -> String {
    let tokens = &summary.tokens;
    let all = tokens.input + tokens.cache_create + tokens.cache_read;
    let hit = if all > 0.0 {
        format!("{}%", to_fixed(tokens.cache_read / all * 100.0, 1))
    } else {
        "n/a".to_owned()
    };
    let mean = if tokens.turns > 0.0 {
        tokens.context_sum / tokens.turns
    } else {
        0.0
    };

    format!(
        "tokens  in {} out {} cache w {} r {}  hit {hit}  context {} mean, {} peak",
        format_tokens(tokens.input),
        format_tokens(tokens.output),
        format_tokens(tokens.cache_create),
        format_tokens(tokens.cache_read),
        format_tokens(mean),
        format_tokens(tokens.peak_context),
    )
}

fn extra_line(summary: &Summary) -> String {
    let mut parts = Vec::new();

    if summary.cost.priced + summary.cost.unpriced > 0.0 {
        parts.push(format!("cost {}", cost_label(&summary.cost)));
    }

    if let Some(compaction) = summary.compaction.filter(|found| found.count > 0.0) {
        parts.push(format!(
            "{} compaction{} ({} auto)",
            js_str(compaction.count),
            if compaction.count.total_cmp(&1.0).is_eq() {
                ""
            } else {
                "s"
            },
            js_str(compaction.auto)
        ));
    }

    if let Some(subagents) = summary.subagents.filter(|found| found.count > 0.0) {
        parts.push(format!(
            "{} subagent run{} {}, cost {}",
            js_str(subagents.count),
            if subagents.count.total_cmp(&1.0).is_eq() {
                ""
            } else {
                "s"
            },
            duration(subagents.ms),
            cost_label(&subagents.cost)
        ));
    }

    if parts.is_empty() {
        String::new()
    } else {
        format!("more    {}", parts.join("   "))
    }
}

fn stages_line(stages: &[StageTally]) -> String {
    let mut spent: Vec<&StageTally> = stages.iter().filter(|stage| stage.wall_ms > 0.0).collect();

    spent.sort_by(|first, second| second.wall_ms.total_cmp(&first.wall_ms));

    let parts: Vec<String> = spent
        .into_iter()
        .map(|stage| {
            let times = if stage.entries > 1.0 {
                format!(" ×{}", js_str(stage.entries))
            } else {
                String::new()
            };

            format!(
                "{} {}{times}",
                stage_label(&stage.stage),
                duration(stage.wall_ms)
            )
        })
        .collect();

    if parts.is_empty() {
        String::new()
    } else {
        format!("stages  {}", parts.join(" · "))
    }
}

fn workspace_details(entry: Option<&WorkspaceSummary>) -> [String; 6] {
    let Some(entry) = entry else {
        return Default::default();
    };
    let summary = &entry.summary;

    [
        tools_line(summary),
        check_groups_line(summary),
        waits_line(summary),
        if summary.tokens.calls > 0.0 {
            tokens_line(summary)
        } else {
            String::new()
        },
        extra_line(summary),
        stages_line(&entry.stages),
    ]
}

fn top_groups(repo: &RepoSummary) -> Vec<(&String, &RepoGroup)> {
    let mut groups: Vec<_> = repo.groups.iter().collect();

    groups.sort_by(|(first_name, first), (second_name, second)| {
        second
            .ms
            .total_cmp(&first.ms)
            .then_with(|| locale_cmp(first_name, second_name))
    });

    groups
}

fn repo_line(row: &RepoSummary) -> String {
    let groups = top_groups(row);
    let (name, share) = groups
        .first()
        .map_or((String::new(), String::new()), |(name, group)| {
            ((*name).clone(), pct(group.ms, row.ms))
        });

    format!(
        "{} {} {} {} {}  {name} {share}",
        pad_end(&head(&row.repo, 22), 22),
        pad_start(&js_str(row.count), 5),
        pad_start(&duration(row.ms), 9),
        pad_start(&duration(row.queued_ms), 9),
        pad_start(&js_str(row.failed), 6),
    )
}

fn repo_details(chosen: Option<&RepoSummary>) -> [String; 3] {
    let Some(repo) = chosen else {
        return Default::default();
    };
    let groups = top_groups(repo);

    if groups.is_empty() {
        return Default::default();
    }

    let shares: Vec<String> = groups
        .iter()
        .take(5)
        .map(|(name, group)| {
            format!(
                "{name} {}× {} {}{}",
                js_str(group.count),
                duration(group.ms),
                pct(group.ms, repo.ms),
                failed_note(group.failed)
            )
        })
        .collect();
    let commands: Vec<String> = groups
        .iter()
        .take(3)
        .map(|(name, group)| format!("{name}: {}", group.fulls.first().unwrap_or(name)))
        .collect();
    let queued: Vec<String> = groups
        .iter()
        .take(5)
        .map(|(name, group)| format!("{name} {}", duration(group.queued_ms)))
        .collect();

    [
        format!("groups  {}", shares.join("   ")),
        format!("command {}", commands.join("   ")),
        format!("queued  {}", queued.join("   ")),
    ]
}

fn sorted_title(base: &str, window: &str, title: &str) -> String {
    if title.is_empty() {
        format!("{base} · {window}")
    } else {
        format!("{base} · {window} · {title}")
    }
}

struct Page<'a> {
    title: String,
    header: String,
    lines: Vec<String>,
    details: Vec<String>,
    empty: &'a str,
    other: &'a str,
    count: usize,
    noun: &'a str,
    chrome: usize,
}

fn render(page: &Page<'_>, cursor: ListCursor, frame: &ViewFrame<'_>) -> Vec<String> {
    let inner = frame.width.saturating_sub(4);
    let body = frame.height.saturating_sub(page.chrome).max(1);
    let legend = format!(
        "j/k move   g/G ends   </> column   v view   S asc/desc   r reload   q quit   w window   {}",
        page.other
    );
    let mut rows = vec![
        box_top(&page.title, frame.width),
        box_row(&dim(&fit(&page.header, inner))),
    ];

    rows.extend(selectable_rows(&page.lines, cursor, inner));
    rows.extend(filler_rows(
        page.lines.len(),
        body,
        inner,
        (page.count == 0).then_some(page.empty),
    ));
    rows.extend(page.details.iter().map(|line| box_row(&fit(line, inner))));
    rows.push(footer_row(frame.message, &legend, inner));
    rows.push(box_bottom(
        frame.width,
        &plural(page.count, page.noun),
        Color::Yellow,
    ));

    rows
}

/// The sessions view as screen rows: `list` is in the order shown, `cursor.offset` its first row.
#[must_use]
pub fn render_sessions(
    list: &[WorkspaceSummary],
    cursor: ListCursor,
    frame: &ViewFrame<'_>,
) -> Vec<String> {
    let sort = frame.sort;
    let body = frame.height.saturating_sub(SESSIONS_CHROME).max(1);
    let mark = |label: &str, padded: String, id: &str| mark_cell(&padded, label, sort, id, false);
    let header = format!(
        "{} {} {}  {} {} {} {}  {} {}",
        mark("workspace", pad_end("workspace", 22), "workspace"),
        mark("turns", pad_start("turns", 5), "turns"),
        mark("in turns", pad_start("in turns", 8), "in turns"),
        mark("model", pad_start("model", 6), "model"),
        mark("tools", pad_start("tools", 6), "tools"),
        mark("block", pad_start("block", 6), "block"),
        mark("idle", pad_start("idle", 6), "idle"),
        mark("checks", pad_start("checks", 6), "checks"),
        mark("check time", pad_start("check time", 10), "check time"),
    );
    let title = sort_title(sort, &WORKSPACE_COLUMNS);

    render(
        &Page {
            title: sorted_title("Stats", frame.window_label, &title),
            header,
            lines: list
                .iter()
                .skip(cursor.offset)
                .take(body)
                .map(workspace_line)
                .collect(),
            details: workspace_details(list.get(cursor.selected)).to_vec(),
            empty: "no history yet: it fills as Claude and checks run",
            other: "b by repo",
            count: list.len(),
            noun: "workspace",
            chrome: SESSIONS_CHROME,
        },
        cursor,
        frame,
    )
}

/// The repos view as screen rows.
#[must_use]
pub fn render_repos(
    list: &[RepoSummary],
    cursor: ListCursor,
    frame: &ViewFrame<'_>,
) -> Vec<String> {
    let sort = frame.sort;
    let body = frame.height.saturating_sub(VIEW_CHROME).max(1);
    let mark = |label: &str, padded: String, id: &str| mark_cell(&padded, label, sort, id, false);
    let header = format!(
        "{} {} {} {} {}  slowest group",
        mark("repo", pad_end("repo", 22), "repo"),
        mark("runs", pad_start("runs", 5), "runs"),
        mark("run time", pad_start("run time", 9), "run time"),
        mark("queued", pad_start("queued", 9), "queued"),
        mark("failed", pad_start("failed", 6), "failed"),
    );
    let title = sort_title(sort, &REPO_COLUMNS);

    render(
        &Page {
            title: sorted_title("Stats by repo", frame.window_label, &title),
            header,
            lines: list
                .iter()
                .skip(cursor.offset)
                .take(body)
                .map(repo_line)
                .collect(),
            details: repo_details(list.get(cursor.selected)).to_vec(),
            empty: "no check runs yet: they fill as `overbridge check` runs",
            other: "b by workspace",
            count: list.len(),
            noun: "repo",
            chrome: VIEW_CHROME,
        },
        cursor,
        frame,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranked_by_time_then_name() {
        let row = |name: &str, turn_ms: f64| WorkspaceSummary {
            ws: name.to_owned(),
            summary: Summary {
                turn_ms,
                ..Summary::default()
            },
            stages: Vec::new(),
        };
        let list = list_sessions(&[row("b", 1.0), row("c", 9.0), row("a", 1.0)], None);

        assert_eq!(
            list.iter()
                .map(|entry| entry.ws.as_str())
                .collect::<Vec<_>>(),
            ["c", "a", "b"]
        );
    }
}
