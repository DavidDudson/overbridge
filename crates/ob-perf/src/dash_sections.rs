//! The dashboard's extra sections: stages, reclaims, denials, pull requests, cycles, queue pressure, idle claims and the slowest commands.

use ob_history::num::{js_str, to_f64};
use ob_table::mark_cell;
use ob_termtext::{bold, dim};

use crate::commands::{COMMAND_COLUMNS, CommandRow};
use crate::dash_builder::{Builder, Table};
use crate::dash_rows::{
    CYCLE_COLUMNS, IDLE_COLUMNS, PR_COLUMNS, RECLAIM_COLUMNS, STAGE_COLUMNS, TASK_COLUMNS,
    cycle_lines, pr_lines, pressure_lines, reclaim_lines, stage_table_lines, task_lines,
};
use crate::denials::DENIAL_COLUMNS;
use crate::fmt::duration;
use crate::text::{ago, head, pad_end, pad_start};

/// Every extra section, in the order the dashboard draws them.
pub(crate) fn extra_sections(builder: &mut Builder<'_>) {
    stages_section(builder);
    tasks_section(builder);
    reclaims_section(builder);
    denials_section(builder);
    prs_section(builder);
    cycles_section(builder);
    pressure_section(builder);
    idle_section(builder);
    commands_section(builder);
}

fn stages_section(builder: &mut Builder<'_>) {
    let stages = builder.extra.stages;

    if stages.is_empty() {
        return;
    }

    builder.lines.push(String::new());

    let (rows, state) = builder.open(
        Table {
            id: "stages",
            title: "Time per stage",
            limit: usize::MAX,
        },
        &STAGE_COLUMNS,
        stages,
    );
    let mark = |label: &str, padded: String, id: &str| mark_cell(&padded, label, state, id, false);

    builder.lines.push(dim(&format!(
        "  {} {}      {} {}  turns, turn time, tokens, cost, checks, waiting on others",
        mark("stage", pad_end("stage", 13), "stage"),
        mark("in", pad_start("in", 4), "in"),
        mark("wall", pad_start("wall", 7), "wall"),
        pad_start("share", 5),
    )));

    for line in stage_table_lines(&rows) {
        builder.lines.push(format!("  {line}"));
    }
}

fn tasks_section(builder: &mut Builder<'_>) {
    let tasks = builder.extra.tasks;

    if tasks.is_empty() {
        return;
    }

    builder.lines.push(String::new());

    let (rows, _) = builder.open(
        Table {
            id: "tasks",
            title: "Tasks and acceptance criteria",
            limit: usize::MAX,
        },
        &TASK_COLUMNS,
        tasks,
    );

    for (row, line) in rows.iter().zip(task_lines(&rows)) {
        let line = if row.removed { dim(&line) } else { line };
        builder.lines.push(format!("  {line}"));
    }
}

fn reclaims_section(builder: &mut Builder<'_>) {
    let reclaims = builder.extra.reclaims;

    if reclaims.is_empty() {
        return;
    }

    builder.lines.push(String::new());

    let (rows, _) = builder.open(
        Table {
            id: "reclaims",
            title: "Reclaimed (a workspace held most of the machine. Its builds were stopped)",
            limit: 12,
        },
        &RECLAIM_COLUMNS,
        reclaims,
    );

    for line in reclaim_lines(&rows) {
        builder.lines.push(format!("  {line}"));
    }
}

fn denials_section(builder: &mut Builder<'_>) {
    let denials = builder.extra.denials;

    if denials.is_empty() {
        return;
    }

    builder.lines.push(String::new());

    let (rows, _) = builder.open(
        Table {
            id: "denials",
            title: "Tool denials (the denials view has every case)",
            limit: 8,
        },
        &DENIAL_COLUMNS,
        denials,
    );
    let now = builder.extra.now;

    for row in rows {
        builder.lines.push(format!(
            "  {} {} {}  {}  last {}",
            pad_end(&row.source, 10),
            pad_end(&head(&row.rule, 56), 56),
            pad_start(&format!("{}×", row.count), 6),
            pad_start(&format!("{} ws", row.workspaces.len()), 6),
            ago(now.saturating_sub(row.last_at)),
        ));
    }
}

fn prs_section(builder: &mut Builder<'_>) {
    let prs = builder.extra.prs;

    if prs.is_empty() {
        return;
    }

    builder.lines.push(String::new());

    let (rows, _) = builder.open(
        Table {
            id: "prs",
            title: "Pull requests",
            limit: 12,
        },
        &PR_COLUMNS,
        prs,
    );

    for line in pr_lines(&rows) {
        builder.lines.push(format!("  {line}"));
    }
}

fn cycles_section(builder: &mut Builder<'_>) {
    let cycles = builder.extra.cycles;

    if cycles.is_empty() {
        return;
    }

    builder.lines.push(String::new());

    let (rows, _) = builder.open(
        Table {
            id: "cycles",
            title: "Cycle time per item",
            limit: 12,
        },
        &CYCLE_COLUMNS,
        cycles,
    );

    for line in cycle_lines(&rows) {
        builder.lines.push(format!("  {line}"));
    }
}

fn pressure_section(builder: &mut Builder<'_>) {
    let lines = builder.extra.pressure.map_or_default(pressure_lines);

    if lines.is_empty() {
        return;
    }

    builder.lines.push(String::new());
    builder.lines.push(bold("Check queue pressure"));

    for line in lines {
        builder.lines.push(format!("  {line}"));
    }
}

fn idle_section(builder: &mut Builder<'_>) {
    let idle = builder.extra.idle;

    if idle.is_empty() {
        return;
    }

    builder.lines.push(String::new());

    let title = format!(
        "Idle claims (no turn in {}+ days): icebox candidates",
        js_str(builder.extra.idle_days.unwrap_or(7.0))
    );
    let (rows, _) = builder.open(
        Table {
            id: "idle",
            title: &title,
            limit: 12,
        },
        &IDLE_COLUMNS,
        idle,
    );

    for row in rows {
        builder.lines.push(format!(
            "  {} idle {}d{}",
            pad_end(&head(&row.ws, 28), 28),
            js_str(row.idle_days),
            if row.last_turn_at.is_none() {
                " (never had a turn)"
            } else {
                ""
            },
        ));
    }
}

/// Commands by their longest run, longest first.
pub(crate) fn by_worst_run(rows: &[CommandRow]) -> Vec<CommandRow> {
    let mut commands = rows.to_vec();

    commands.sort_by_key(|row| std::cmp::Reverse(row.max_ms));

    commands
}

fn commands_section(builder: &mut Builder<'_>) {
    let commands = by_worst_run(builder.extra.commands);

    if commands.is_empty() {
        return;
    }

    builder.lines.push(String::new());

    for row in builder
        .open(
            Table {
                id: "commands",
                title: "Slowest commands (by worst run)",
                limit: 5,
            },
            &COMMAND_COLUMNS,
            &commands,
        )
        .0
    {
        builder.lines.push(format!(
            "  {} {} {} worst {}  {}×",
            pad_end(&head(&row.label, 28), 28),
            pad_end(&row.source, 5),
            pad_end(&row.cls, 9),
            pad_start(&duration(to_f64(row.max_ms)), 7),
            row.count,
        ));
    }
}
