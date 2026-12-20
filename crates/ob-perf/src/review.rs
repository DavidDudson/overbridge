//! The Mob review view: each reviewer's metrics, and the recent panels with their findings (`src/perf-review.ts`).

use ob_history::num::{js_str, round_js, to_fixed};
use ob_table::{Cell, Column, Kind, SortState, locale_cmp, mark_cell, sort_rows, sort_title};
use ob_termtext::{Color, box_bottom, box_row, box_top, colorize, fit, plural};
use serde::Deserialize;

use crate::fmt::duration;
use crate::frame::{ListCursor, VIEW_CHROME, ViewFrame, filler_rows, footer_row, selectable_rows};
use crate::text::{ago, head, pad_end, pad_start};

const LEGEND_REVIEWERS: &str = "j/k move   g/G ends   </> column   ⏎ runs   v view   s order   f repo   S asc/desc   r reload   q quit   w window   b workspace";
const LEGEND_RUNS: &str = "j/k move   g/G ends   </> column   ⏎ reviewers   v view   s order   f repo   S asc/desc   r reload   q quit   w window   b workspace";
const NO_PANELS: &str = "no mob-review panels yet: ship-pr and review-pr record each run";

/// Findings per severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct SeverityCounts {
    #[serde(rename = "changeRequested")]
    pub change_requested: i64,
    pub nit: i64,
    pub future: i64,
}

impl SeverityCounts {
    const fn total(self) -> i64 {
        self.change_requested
            .saturating_add(self.nit)
            .saturating_add(self.future)
    }
}

/// One reviewer's metrics over the panels in view.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ReviewerRow {
    pub name: String,
    pub runs: i64,
    pub failed: i64,
    #[serde(rename = "skippedRate")]
    pub skipped_rate: f64,
    #[serde(rename = "totalMs")]
    pub total_ms: f64,
    #[serde(rename = "medianMs")]
    pub median_ms: Option<f64>,
    #[serde(rename = "p95Ms")]
    pub p95_ms: Option<f64>,
    pub found: SeverityCounts,
    #[serde(rename = "foundTotal")]
    pub found_total: i64,
    #[serde(rename = "perRun")]
    pub per_run: f64,
    #[serde(rename = "hitRate")]
    pub hit_rate: f64,
    pub kept: i64,
    #[serde(rename = "fixedRate")]
    pub fixed_rate: Option<f64>,
    #[serde(rename = "duplicateRate")]
    pub duplicate_rate: Option<f64>,
    pub useful: i64,
    #[serde(rename = "usefulPerMin")]
    pub useful_per_min: Option<f64>,
    #[serde(rename = "usefulPerUsd")]
    pub useful_per_usd: Option<f64>,
    #[serde(rename = "costUsd")]
    pub cost_usd: Option<f64>,
    /// `never-finds` or `only-duplicates`.
    pub verdict: Option<String>,
}

/// One finding as the panel recorded it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FindingNote {
    pub severity: String,
    pub file: String,
    pub line: i64,
    pub summary: String,
    pub outcome: String,
}

/// What one reviewer of a panel reported.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PanelReviewer {
    pub name: String,
    pub status: Option<String>,
    pub found: SeverityCounts,
    pub kept: SeverityCounts,
    pub findings: Option<Vec<FindingNote>>,
}

/// Why a persona was left out of a panel.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SkippedWhy {
    pub name: String,
    pub reason: String,
}

/// One mob-review panel, as the review record keeps it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RunRow {
    pub at: i64,
    pub status: Option<String>,
    pub trigger: Option<String>,
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub reviewers: Vec<PanelReviewer>,
    #[serde(rename = "wallMs")]
    pub wall_ms: Option<f64>,
    pub panel: Option<String>,
    #[serde(rename = "codeReview")]
    pub code_review: Option<bool>,
    #[serde(rename = "skippedWhy")]
    pub skipped_why: Option<Vec<SkippedWhy>>,
}

struct RunCounts {
    found: i64,
    kept: i64,
    fixed: i64,
    failed: i64,
}

fn run_counts(run: &RunRow) -> RunCounts {
    let count = |value: usize| i64::try_from(value).unwrap_or(i64::MAX);

    RunCounts {
        found: run
            .reviewers
            .iter()
            .fold(0, |sum, rev| sum.saturating_add(rev.found.total())),
        kept: run
            .reviewers
            .iter()
            .fold(0, |sum, rev| sum.saturating_add(rev.kept.total())),
        fixed: run.reviewers.iter().fold(0, |sum, rev| {
            sum.saturating_add(count(
                rev.findings
                    .iter()
                    .flatten()
                    .filter(|finding| finding.outcome == "fixed")
                    .count(),
            ))
        }),
        failed: count(
            run.reviewers
                .iter()
                .filter(|rev| matches!(rev.status.as_deref(), Some("failed" | "timed-out")))
                .count(),
        ),
    }
}

const fn number(value: i64) -> Cell {
    Cell::Number(value)
}

const fn float(value: f64) -> Cell {
    Cell::Float(value)
}

const fn maybe(value: Option<f64>) -> Option<Cell> {
    match value {
        Some(found) => Some(Cell::Float(found)),
        None => None,
    }
}

fn text(value: &str) -> Cell {
    Cell::Text(value.to_owned())
}

const fn column<T>(
    id: &'static str,
    label: &'static str,
    kind: Kind,
    value: fn(&T) -> Option<Cell>,
) -> Column<T> {
    Column {
        id,
        label,
        kind,
        starts_asc: false,
        value,
    }
}

/// The reviewer rows' columns: what the header cells are and how each sorts. A reviewer with no value for one sorts last.
pub const REVIEWER_COLUMNS: [Column<ReviewerRow>; 14] = [
    column("reviewer", "reviewer", Kind::Text, |row| {
        Some(text(&row.name))
    }),
    column("runs", "runs", Kind::Number, |row| Some(number(row.runs))),
    column("fail", "fail", Kind::Number, |row| Some(number(row.failed))),
    column("skip", "skip", Kind::Number, |row| {
        Some(float(row.skipped_rate))
    }),
    column("found", "found", Kind::Number, |row| {
        Some(number(row.found_total))
    }),
    column("/run", "/run", Kind::Number, |row| Some(float(row.per_run))),
    column("fixed", "fixed", Kind::Number, |row| maybe(row.fixed_rate)),
    column("dup", "dup", Kind::Number, |row| maybe(row.duplicate_rate)),
    column("median", "median", Kind::Number, |row| maybe(row.median_ms)),
    column("p95", "p95", Kind::Number, |row| maybe(row.p95_ms)),
    column("total", "total", Kind::Number, |row| {
        Some(float(row.total_ms))
    }),
    column("use/min", "use/min", Kind::Number, |row| {
        maybe(row.useful_per_min)
    }),
    column("use/$", "use/$", Kind::Number, |row| {
        maybe(row.useful_per_usd)
    }),
    column("cost", "cost", Kind::Number, |row| maybe(row.cost_usd)),
];

/// The panel rows' columns. `ago` sorts by time, so its first press lists the newest first.
pub const RUN_COLUMNS: [Column<RunRow>; 10] = [
    Column {
        id: "ago",
        label: "ago",
        kind: Kind::Number,
        starts_asc: true,
        value: |row| Some(number(row.at.saturating_neg())),
    },
    column("status", "status", Kind::Text, |row| {
        Some(text(row.status.as_deref().unwrap_or("ok")))
    }),
    column("trigger", "trigger", Kind::Text, |row| {
        Some(text(row.trigger.as_deref().unwrap_or("?")))
    }),
    column("repo", "repo", Kind::Text, |row| {
        Some(text(row.repo.as_deref().unwrap_or("?")))
    }),
    column("branch", "branch", Kind::Text, |row| {
        Some(text(row.branch.as_deref().unwrap_or("")))
    }),
    column("rev", "rev", Kind::Number, |row| {
        Some(number(
            i64::try_from(row.reviewers.len()).unwrap_or(i64::MAX),
        ))
    }),
    column("found", "found", Kind::Number, |row| {
        Some(number(run_counts(row).found))
    }),
    column("kept", "kept", Kind::Number, |row| {
        Some(number(run_counts(row).kept))
    }),
    column("fixed", "fixed", Kind::Number, |row| {
        Some(number(run_counts(row).fixed))
    }),
    column("wall", "wall", Kind::Number, |row| maybe(row.wall_ms)),
];

/// The columns `s` steps through for reviewers.
pub const REVIEWER_PRESETS: [&str; 5] = ["use/min", "runs", "found", "p95", "cost"];

/// The columns `s` steps through for panels.
pub const RUN_PRESETS: [&str; 5] = ["ago", "found", "kept", "fixed", "wall"];

/// The sort the reviewers start in: the slowest reviewer (p95).
pub const REVIEWER_DEFAULT: SortState = SortState {
    column: "p95",
    desc: true,
};

/// The sort the panels start in: the slowest panel (wall).
pub const RUN_DEFAULT: SortState = SortState {
    column: "wall",
    desc: true,
};

/// The reviewers ordered by `sort` (the default when none); equal rows go by name.
#[must_use]
pub fn list_reviewers(rows: &[ReviewerRow], sort: Option<SortState>) -> Vec<ReviewerRow> {
    let mut named = rows.to_vec();

    named.sort_by(|first, second| locale_cmp(&first.name, &second.name));

    sort_rows(&named, &REVIEWER_COLUMNS, sort.or(Some(REVIEWER_DEFAULT)))
}

/// The panels, newest first unless `sort` says otherwise.
#[must_use]
pub fn list_runs(rows: &[RunRow], sort: Option<SortState>) -> Vec<RunRow> {
    let mut newest = rows.to_vec();

    newest.sort_by_key(|row| std::cmp::Reverse(row.at));

    sort_rows(&newest, &RUN_COLUMNS, sort)
}

/// What the view lists.
#[derive(Debug, Clone, Copy)]
pub enum ReviewList<'a> {
    Reviewers(&'a [ReviewerRow]),
    Runs(&'a [RunRow]),
}

/// The repo and workspace the list is narrowed to, for the title.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReviewScope<'a> {
    pub repo: Option<&'a str>,
    pub ws: Option<&'a str>,
}

fn share(value: Option<f64>) -> String {
    value.map_or_else(
        || "—".to_owned(),
        |found| format!("{}%", js_str(round_js(100.0 * found))),
    )
}

fn one(value: Option<f64>) -> String {
    value.map_or_else(|| "—".to_owned(), |found| to_fixed(found, 1))
}

fn reviewer_line(row: &ReviewerRow) -> String {
    let cost = row.cost_usd.map_or_else(
        || pad_start("—", 6),
        |value| pad_start(&format!("${}", to_fixed(value, 2)), 6),
    );

    format!(
        "{} {} {} {} {} {} {} {} {} {} {} {} {} {cost}",
        pad_end(&head(&row.name, 22), 22),
        pad_start(&row.runs.to_string(), 4),
        pad_start(&row.failed.to_string(), 4),
        pad_start(&share(Some(row.skipped_rate)), 5),
        pad_start(&row.found_total.to_string(), 5),
        pad_start(&one(Some(row.per_run)), 5),
        pad_start(&share(row.fixed_rate), 5),
        pad_start(&share(row.duplicate_rate), 5),
        pad_start(&duration(row.median_ms.unwrap_or(0.0)), 7),
        pad_start(&duration(row.p95_ms.unwrap_or(0.0)), 7),
        pad_start(&duration(row.total_ms), 7),
        pad_start(&one(row.useful_per_min), 7),
        pad_start(&one(row.useful_per_usd), 7),
    )
}

fn reviewer_head(sort: Option<SortState>) -> String {
    let cell = |label: &str, width: usize, id: &str, left: bool| {
        let padded = if left {
            pad_end(label, width)
        } else {
            pad_start(label, width)
        };

        mark_cell(&padded, label, sort, id, false)
    };

    [
        cell("reviewer", 22, "reviewer", true),
        cell("runs", 4, "runs", false),
        cell("fail", 4, "fail", false),
        cell("skip", 5, "skip", false),
        cell("found", 5, "found", false),
        cell("/run", 5, "/run", false),
        cell("fixed", 5, "fixed", false),
        cell("dup", 5, "dup", false),
        cell("median", 7, "median", false),
        cell("p95", 7, "p95", false),
        cell("total", 7, "total", false),
        cell("use/min", 7, "use/min", false),
        cell("use/$", 7, "use/$", false),
        cell("cost", 6, "cost", false),
    ]
    .join(" ")
}

fn run_head(sort: Option<SortState>) -> String {
    let cell = |label: &str, width: usize, id: &str, left: bool| {
        let padded = if left {
            pad_end(label, width)
        } else {
            pad_start(label, width)
        };

        mark_cell(&padded, label, sort, id, false)
    };

    format!(
        "{} {} {} {} {}{}     {}{}{}  {}",
        cell("ago", 4, "ago", false),
        cell("status", 7, "status", true),
        cell("trigger", 9, "trigger", true),
        cell("repo", 16, "repo", true),
        cell("branch", 26, "branch", true),
        cell("rev", 4, "rev", false),
        cell("found", 11, "found", true),
        cell("kept", 10, "kept", true),
        cell("fixed", 10, "fixed", true),
        cell("wall", 6, "wall", true),
    )
}

fn run_line(run: &RunRow, now: i64) -> String {
    let counts = run_counts(run);
    let failed = if counts.failed > 0 {
        format!(" {} failed", counts.failed)
    } else {
        String::new()
    };
    let wall = run
        .wall_ms
        .map_or_else(String::new, |ms| format!("  {}", duration(ms)));

    format!(
        "{} {} {} {} {} {} rev {} found {} kept {} fixed{failed}{wall}",
        pad_start(&ago(now.saturating_sub(run.at)), 4),
        pad_end(run.status.as_deref().unwrap_or("ok"), 7),
        pad_end(run.trigger.as_deref().unwrap_or("?"), 9),
        pad_end(&head(run.repo.as_deref().unwrap_or("?"), 16), 16),
        pad_end(&head(run.branch.as_deref().unwrap_or(""), 26), 26),
        pad_start(&run.reviewers.len().to_string(), 3),
        pad_start(&counts.found.to_string(), 4),
        pad_start(&counts.kept.to_string(), 4),
        pad_start(&counts.fixed.to_string(), 4),
    )
}

fn reviewer_detail(row: Option<&ReviewerRow>, inner: usize) -> Vec<String> {
    let Some(row) = row else {
        return vec![fit("", inner), fit("", inner), fit("", inner)];
    };
    let lead = match row.verdict.as_deref() {
        Some("never-finds") => Some("found nothing in"),
        Some("only-duplicates") => Some("only duplicates in"),
        _ => None,
    };
    let verdict = lead.map_or_else(String::new, |lead| {
        colorize(
            &format!("{lead} {} runs: a candidate for review.exclude", row.runs),
            Color::Red,
        )
    });

    vec![
        fit(
            &format!(
                "found    {} change-requested, {} nit, {} future; {} kept, {} useful; hit rate {}",
                row.found.change_requested,
                row.found.nit,
                row.found.future,
                row.kept,
                row.useful,
                share(Some(row.hit_rate))
            ),
            inner,
        ),
        fit(
            &format!(
                "time     {} total, median {}, p95 {}",
                duration(row.total_ms),
                duration(row.median_ms.unwrap_or(0.0)),
                duration(row.p95_ms.unwrap_or(0.0))
            ),
            inner,
        ),
        fit(&verdict, inner),
    ]
}

fn run_detail(run: Option<&RunRow>, inner: usize) -> Vec<String> {
    let findings: Vec<String> = run.map_or_else(Vec::new, |run| {
        run.reviewers
            .iter()
            .flat_map(|rev| {
                rev.findings
                    .iter()
                    .flatten()
                    .filter(|finding| finding.outcome != "duplicate")
                    .map(|finding| {
                        format!(
                            "{}: {} {}:{} {} [{}]",
                            rev.name,
                            finding.severity,
                            finding.file,
                            finding.line,
                            finding.summary,
                            finding.outcome
                        )
                    })
            })
            .collect()
    });
    let panel = run.map_or_else(String::new, |run| {
        let skipped = run
            .skipped_why
            .iter()
            .flatten()
            .map(|why| format!("{} ({})", why.name, why.reason))
            .collect::<Vec<_>>()
            .join(", ");

        format!(
            "panel    {}{}; skipped: {}",
            run.panel.as_deref().unwrap_or("?"),
            if run.code_review == Some(false) {
                ""
            } else {
                " + code-review"
            },
            if skipped.is_empty() { "none" } else { &skipped }
        )
    });

    vec![
        fit(&panel, inner),
        fit(findings.first().map_or("", String::as_str), inner),
        fit(findings.get(1).map_or("", String::as_str), inner),
    ]
}

/// The Mob review view as screen rows. The selected row's detail (a reviewer's verdict, or a panel's findings) shows below. `now` is epoch ms.
#[must_use]
pub fn render_review(
    list: ReviewList<'_>,
    cursor: ListCursor,
    frame: &ViewFrame<'_>,
    scope: ReviewScope<'_>,
    now: i64,
) -> Vec<String> {
    let inner = frame.width.saturating_sub(4);
    let body = frame.height.saturating_sub(VIEW_CHROME).max(1);
    let sort = frame.sort;
    let (kind, titled, head_line, lines, legend) = match list {
        ReviewList::Reviewers(rows) => (
            "reviewers",
            sort_title(sort, &REVIEWER_COLUMNS),
            reviewer_head(sort),
            rows.iter().map(reviewer_line).collect::<Vec<_>>(),
            LEGEND_REVIEWERS,
        ),
        ReviewList::Runs(rows) => (
            "review runs",
            sort_title(sort, &RUN_COLUMNS),
            run_head(sort),
            rows.iter().map(|row| run_line(row, now)).collect(),
            LEGEND_RUNS,
        ),
    };
    let scope_text = [
        scope.repo.map(|repo| format!("repo {repo}")),
        scope.ws.map(|ws| format!("ws {ws}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ");
    let scoped = if scope_text.is_empty() {
        String::new()
    } else {
        format!(" · {scope_text}")
    };
    let order = if titled.is_empty() {
        "default order"
    } else {
        &titled
    };
    let visible: Vec<String> = lines
        .iter()
        .skip(cursor.offset)
        .take(body)
        .cloned()
        .collect();
    let (details, footer) = match list {
        ReviewList::Reviewers(rows) => (
            reviewer_detail(rows.get(cursor.selected), inner),
            format!(
                "{}, {} to drop",
                plural(rows.len(), "reviewer"),
                rows.iter().filter(|row| row.verdict.is_some()).count()
            ),
        ),
        ReviewList::Runs(rows) => (
            run_detail(rows.get(cursor.selected), inner),
            plural(rows.len(), "panel"),
        ),
    };
    let mut rows = vec![
        box_top(
            &format!(
                "Mob review · {} · {kind}{scoped} · {order}",
                frame.window_label
            ),
            frame.width,
        ),
        box_row(&ob_termtext::dim(&fit(&head_line, inner))),
    ];

    rows.extend(selectable_rows(&visible, cursor, inner));
    rows.extend(filler_rows(
        visible.len(),
        body,
        inner,
        lines.is_empty().then_some(NO_PANELS),
    ));
    rows.extend(details.iter().map(|line| box_row(line)));
    rows.push(footer_row(frame.message, legend, inner));
    rows.push(box_bottom(frame.width, &footer, Color::Yellow));

    rows
}
