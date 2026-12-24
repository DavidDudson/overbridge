use ob_table::{Column, SortState, sort_rows, sort_title};
use ob_termtext::bold;

use crate::commands::CommandRow;
use crate::dash_rows::{
    CheckPressure, CycleRow, IdleWorkspace, PrRow, ReclaimRow, StageTally, TaskRow,
};
use crate::denials::DenialRow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DashTable {
    pub id: &'static str,
    pub line: usize,
}

/// Before the row limit.
pub(crate) fn default_order<T: Clone>(id: &str, columns: &[Column<T>], rows: &[T]) -> Vec<T> {
    sort_rows(rows, columns, default_sort(id))
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DashboardExtra<'a> {
    pub sorts: &'a [(&'a str, SortState)],
    pub focus: Option<&'a str>,
    pub prs: &'a [PrRow],
    pub cycles: &'a [CycleRow],
    pub pressure: Option<&'a CheckPressure>,
    pub idle: &'a [IdleWorkspace],
    /// Days without a turn before a claim counts as idle; 7 when none.
    pub idle_days: Option<f64>,
    pub stages: &'a [StageTally],
    pub tasks: &'a [TaskRow],
    pub reclaims: &'a [ReclaimRow],
    pub denials: &'a [DenialRow],
    pub commands: &'a [CommandRow],
    /// Epoch ms the denials' "last seen" ages count back from.
    pub now: i64,
}

// time sinks start sorted by time, the rest by their problem column
pub(crate) fn default_sort(id: &str) -> Option<SortState> {
    let column = match id {
        "tools" | "bash" | "checks" => "time",
        "skills" => "runs",
        "skill tokens" => "tokens",
        "stages" => "wall",
        "tasks" => "left",
        "reclaims" => "asleep",
        "denials" => "count",
        "prs" => "open→merge",
        "cycles" => "total",
        "idle" => "idle",
        "commands" => "worst",
        _ => return None,
    };

    Some(SortState { column, desc: true })
}

#[derive(Clone, Copy)]
pub(crate) struct Table<'a> {
    pub(crate) id: &'static str,
    pub(crate) title: &'a str,
    pub(crate) limit: usize,
}

pub(crate) struct Builder<'a> {
    pub(crate) lines: Vec<String>,
    pub(crate) tables: Vec<DashTable>,
    pub(crate) extra: DashboardExtra<'a>,
}

impl Builder<'_> {
    pub(crate) fn open<T: Clone>(
        &mut self,
        table: Table<'_>,
        columns: &[Column<T>],
        rows: &[T],
    ) -> (Vec<T>, Option<SortState>) {
        let Table { id, title, limit } = table;
        let state = self
            .extra
            .sorts
            .iter()
            .find(|(key, _)| *key == id)
            .map(|(_, sort)| *sort)
            .or_else(|| default_sort(id));
        let by = sort_title(state, columns);

        if !rows.is_empty() {
            self.tables.push(DashTable {
                id,
                line: self.lines.len(),
            });
        }

        self.lines.push(bold(&format!(
            "{}{title}{}",
            if self.extra.focus == Some(id) {
                "▸ "
            } else {
                ""
            },
            if by.is_empty() {
                String::new()
            } else {
                format!(" · {by}")
            }
        )));

        let sorted = sort_rows(rows, columns, state);

        (sorted.into_iter().take(limit).collect(), state)
    }
}
