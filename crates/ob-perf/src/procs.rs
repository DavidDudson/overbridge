//! The process view: one row per workspace, htop style, with its process tree when expanded (`src/perf-procs.ts`).

use ob_history::num::{round_js, to_f64};
use ob_table::{Cell, Column, Kind, SortState, locale_cmp, mark_cell, sort_rows, sort_title};
use ob_termtext::{Color, bold, box_bottom, box_row, box_top, colorize, dim, fit, inverse};
use serde::Deserialize;

use crate::fmt::{format_cpu, format_kb};
use crate::frame::{ListCursor, VIEW_CHROME, ViewFrame, filler_rows, footer_row};
use crate::text::{head, pad_end, pad_start};

const NAME_CELLS: usize = 32;
const BAR_CELLS: usize = 10;

/// What a group of processes belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupKind {
    Workspace,
    Orchestration,
    Session,
    Server,
    Stray,
    Gone,
}

impl GroupKind {
    pub(crate) const fn urgent(self) -> bool {
        matches!(self, Self::Stray | Self::Gone)
    }
}

/// A running subagent, shown under its workspace's agent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SubagentNode {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
}

/// One process and the processes it started.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ProcNode {
    pub pid: i64,
    pub comm: String,
    pub label: String,
    #[serde(rename = "cpuPercent")]
    pub cpu_percent: f64,
    #[serde(rename = "rssKb")]
    pub rss_kb: f64,
    pub children: Vec<Self>,
}

/// One workspace's (or stray session's) processes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct UsageGroup {
    pub name: String,
    pub kind: GroupKind,
    #[serde(rename = "cpuPercent")]
    pub cpu_percent: f64,
    #[serde(rename = "rssKb")]
    pub rss_kb: f64,
    pub procs: i64,
    pub roots: Vec<ProcNode>,
    pub subagents: Vec<SubagentNode>,
}

/// One process sample.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct UsageSnapshot {
    #[serde(deserialize_with = "crate::whole::whole")]
    pub at: i64,
    pub groups: Vec<UsageGroup>,
}

/// One screen row: a group, a process under it, or a running subagent. `key` keeps the selection across samples.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcRow {
    pub key: String,
    /// The group the row is in, which space expands or collapses.
    pub group: String,
    pub depth: usize,
    pub text: String,
    pub kind: GroupKind,
    pub is_group: bool,
}

/// The group rows' columns: what the header cells are and how each sorts.
pub const PROC_COLUMNS: [Column<UsageGroup>; 4] = [
    Column {
        id: "workspace",
        label: "workspace",
        kind: Kind::Text,
        starts_asc: false,
        value: |group| Some(Cell::Text(group.name.clone())),
    },
    Column {
        id: "procs",
        label: "procs",
        kind: Kind::Number,
        starts_asc: false,
        value: |group| Some(Cell::Number(group.procs)),
    },
    Column {
        id: "cpu",
        label: "cpu",
        kind: Kind::Number,
        starts_asc: false,
        value: |group| Some(Cell::Float(group.cpu_percent)),
    },
    Column {
        id: "mem",
        label: "mem",
        kind: Kind::Number,
        starts_asc: false,
        value: |group| Some(Cell::Float(group.rss_kb)),
    },
];

/// The columns `s` steps through, in order.
pub const PROC_PRESETS: [&str; 3] = ["cpu", "mem", "workspace"];

/// The sort the view starts in: busiest first.
pub const PROC_DEFAULT: SortState = SortState {
    column: "cpu",
    desc: true,
};

/// A CPU meter: one cell per tenth of a core, capped at the width.
fn cpu_bar(percent: f64) -> String {
    let cap = to_f64(BAR_CELLS);
    let filled = round_js(percent / 10.0).clamp(0.0, cap);
    let filled = (0..BAR_CELLS).filter(|cell| to_f64(*cell) < filled).count();

    format!(
        "[{}{}]",
        "|".repeat(filled),
        " ".repeat(BAR_CELLS.saturating_sub(filled))
    )
}

/// Strays and gone workspaces first, then each part in the chosen order; equal rows go by name.
pub(crate) fn sort_groups(groups: &[UsageGroup], sort: Option<SortState>) -> Vec<UsageGroup> {
    let mut by_name = groups.to_vec();

    by_name.sort_by(|first, second| locale_cmp(&first.name, &second.name));

    let (urgent, rest): (Vec<UsageGroup>, Vec<UsageGroup>) =
        by_name.into_iter().partition(|group| group.kind.urgent());

    sort_rows(&urgent, &PROC_COLUMNS, sort)
        .into_iter()
        .chain(sort_rows(&rest, &PROC_COLUMNS, sort))
        .collect()
}

pub(crate) const fn note(kind: GroupKind) -> Option<&'static str> {
    match kind {
        GroupKind::Stray => Some("stray session: the live one does not reach it"),
        GroupKind::Gone => Some("not in state: left by a removed workspace"),
        GroupKind::Workspace
        | GroupKind::Orchestration
        | GroupKind::Session
        | GroupKind::Server => None,
    }
}

fn cells(name: &str, procs: &str, cpu: f64, rss_kb: f64, extra: &str) -> String {
    format!(
        "{} {} {} {} {}  {extra}",
        pad_end(&head(name, NAME_CELLS), NAME_CELLS),
        pad_start(procs, 5),
        pad_start(&format_cpu(cpu), 6),
        cpu_bar(cpu),
        pad_start(&format_kb(rss_kb), 6),
    )
}

fn flatten<'a>(node: &'a ProcNode, into: &mut Vec<&'a ProcNode>) {
    into.push(node);

    for child in &node.children {
        flatten(child, into);
    }
}

/// The busiest process of a group, by CPU then memory; the first of equals.
fn busiest(roots: &[ProcNode]) -> Option<&ProcNode> {
    let mut all = Vec::new();

    for root in roots {
        flatten(root, &mut all);
    }

    all.into_iter().reduce(|best, node| {
        let better = node
            .cpu_percent
            .total_cmp(&best.cpu_percent)
            .then(node.rss_kb.total_cmp(&best.rss_kb))
            .is_gt();

        if better { node } else { best }
    })
}

/// Processes under one parent, busiest first.
pub(crate) fn by_cpu(nodes: &[ProcNode]) -> Vec<&ProcNode> {
    let mut children: Vec<&ProcNode> = nodes.iter().collect();

    children.sort_by(|first, second| {
        second
            .cpu_percent
            .total_cmp(&first.cpu_percent)
            .then(first.pid.cmp(&second.pid))
    });

    children
}

fn walk(group: &UsageGroup, node: &ProcNode, depth: usize, into: &mut Vec<ProcRow>) {
    into.push(ProcRow {
        key: format!("{}:{}", group.name, node.pid),
        group: group.name.clone(),
        depth,
        text: cells(
            &format!("{}{} {}", "  ".repeat(depth), node.pid, node.comm),
            "",
            node.cpu_percent,
            node.rss_kb,
            &node.label,
        ),
        kind: group.kind,
        is_group: false,
    });

    for child in by_cpu(&node.children) {
        walk(group, child, depth.saturating_add(1), into);
    }
}

fn tree_rows(group: &UsageGroup) -> Vec<ProcRow> {
    let mut rows = Vec::new();

    for root in &group.roots {
        walk(group, root, 1, &mut rows);
    }

    rows.extend(group.subagents.iter().map(|agent| {
        let kind = if agent.kind.is_empty() {
            "agent"
        } else {
            &agent.kind
        };

        ProcRow {
            key: format!("{}:sub:{}", group.name, agent.id),
            group: group.name.clone(),
            depth: 1,
            text: format!(
                "{} {}",
                pad_end(&head(&format!("  subagent {kind}"), NAME_CELLS), NAME_CELLS),
                agent.id
            ),
            kind: group.kind,
            is_group: false,
        }
    }));

    rows
}

/// The rows on screen: each group, and under it its process tree when `tree` is on or the group is in `expanded` (not both).
#[must_use]
pub fn proc_rows(
    snapshot: Option<&UsageSnapshot>,
    tree: bool,
    expanded: &[String],
    sort: Option<SortState>,
) -> Vec<ProcRow> {
    let groups = snapshot.map_or_else(Vec::new, |snapshot| sort_groups(&snapshot.groups, sort));

    groups
        .iter()
        .flat_map(|group| {
            let subs = if group.subagents.is_empty() {
                String::new()
            } else {
                format!(
                    "{} subagent{}  ",
                    group.subagents.len(),
                    if group.subagents.len() == 1 { "" } else { "s" }
                )
            };
            let extra = note(group.kind).map_or_else(
                || {
                    let top = busiest(&group.roots).map_or_else(String::new, |node| {
                        format!("top: {} {}", node.comm, format_cpu(node.cpu_percent))
                    });

                    format!("{subs}{top}")
                },
                str::to_owned,
            );
            let open = tree != expanded.contains(&group.name);
            let first = ProcRow {
                key: group.name.clone(),
                group: group.name.clone(),
                depth: 0,
                text: cells(
                    &format!("{} {}", if open { "▾" } else { "▸" }, group.name),
                    &group.procs.to_string(),
                    group.cpu_percent,
                    group.rss_kb,
                    &extra,
                ),
                kind: group.kind,
                is_group: true,
            };
            let mut rows = vec![first];

            if open {
                rows.extend(tree_rows(group));
            }

            rows
        })
        .collect()
}

/// What the process view shows besides its rows: the sample, whether trees are open, and the time its age is read against.
#[derive(Debug, Clone, Copy)]
pub struct ProcsState<'a> {
    pub snapshot: Option<&'a UsageSnapshot>,
    pub tree: bool,
    /// Epoch ms.
    pub now: i64,
}

fn tint(row: &ProcRow, text: &str) -> String {
    if row.kind.urgent() {
        colorize(text, Color::Red)
    } else if row.is_group {
        bold(text)
    } else {
        text.to_owned()
    }
}

fn header(sort: Option<SortState>) -> String {
    let mark = |label: &str, padded: String, id: &str| mark_cell(&padded, label, sort, id, false);

    format!(
        "{} {} {} {} {}  busiest / note",
        mark("workspace", pad_end("workspace", NAME_CELLS), "workspace"),
        mark("procs", pad_start("procs", 5), "procs"),
        mark("cpu", pad_start("cpu", 6), "cpu"),
        " ".repeat(BAR_CELLS.saturating_add(2)),
        mark("mem", pad_start("mem", 6), "mem"),
    )
}

/// The process view as screen rows.
#[must_use]
pub fn render_procs(
    rows: &[ProcRow],
    cursor: ListCursor,
    frame: &ViewFrame<'_>,
    state: &ProcsState<'_>,
) -> Vec<String> {
    let inner = frame.width.saturating_sub(4);
    let body = frame.height.saturating_sub(VIEW_CHROME).max(1);
    let age = state.snapshot.map_or_else(
        || "no sample yet".to_owned(),
        |snapshot| {
            let seconds = round_js(to_f64(state.now.saturating_sub(snapshot.at)) / 1000.0).max(0.0);

            format!("{}s ago", ob_history::num::js_str(seconds))
        },
    );
    let groups = state.snapshot.map_or(&[][..], |snapshot| &*snapshot.groups);
    let procs: i64 = groups.iter().map(|group| group.procs).sum();
    let cpu: f64 = groups.iter().map(|group| group.cpu_percent).sum();
    let rss: f64 = groups.iter().map(|group| group.rss_kb).sum();
    let legend = format!(
        "j/k move   g/G ends   </> column   ␣ expand   v view   s sort   S asc/desc   r refresh   q quit   t tree {}",
        if state.tree { "off" } else { "on" }
    );
    let title = sort_title(frame.sort, &PROC_COLUMNS);
    let title = if title.is_empty() {
        "default order"
    } else {
        &title
    };
    let visible: Vec<&ProcRow> = rows.iter().skip(cursor.offset).take(body).collect();
    let mut out = vec![
        box_top(&format!("Processes · {title} · {age}"), frame.width),
        box_row(&dim(&fit(&header(frame.sort), inner))),
    ];

    for (index, row) in visible.iter().enumerate() {
        let text = fit(&row.text, inner);

        out.push(box_row(
            &if cursor.offset.saturating_add(index) == cursor.selected {
                inverse(&text)
            } else {
                tint(row, &text)
            },
        ));
    }

    out.extend(filler_rows(
        visible.len(),
        body,
        inner,
        rows.is_empty()
            .then_some("no processes sampled yet: the server samples every 10 s"),
    ));
    out.push(box_row(&fit(
        &format!(
            "total   {procs} processes   cpu {}   mem {}",
            format_cpu(cpu),
            format_kb(rss)
        ),
        inner,
    )));
    out.push(box_row(&fit("", inner)));
    out.push(box_row(&fit("", inner)));
    out.push(footer_row(frame.message, &legend, inner));
    out.push(box_bottom(
        frame.width,
        &format!("{} groups", groups.len()),
        Color::Yellow,
    ));

    out
}
