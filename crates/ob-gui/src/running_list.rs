use ob_gui_api::{Resource, Token};
use ob_gui_views::{Cell, Column, Kind, TableRow, TableState, Value};
use ob_proto::gui::{AppStarter, AppUsage};

use crate::running::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chip {
    Problems,
    FromWorkspaces,
    FromMain,
    StartedByYou,
    StartedByClaude,
    /// The only chip that lists stopped apps with nothing left over.
    Stopped,
}

impl Chip {
    pub(crate) const ALL: [Self; 6] = [
        Self::Problems,
        Self::FromWorkspaces,
        Self::FromMain,
        Self::StartedByYou,
        Self::StartedByClaude,
        Self::Stopped,
    ];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Problems => "Problems",
            Self::FromWorkspaces => "From workspaces",
            Self::FromMain => "From main",
            Self::StartedByYou => "Started by you",
            Self::StartedByClaude => "Started by Claude",
            Self::Stopped => "Stopped",
        }
    }

    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Problems => "1",
            Self::FromWorkspaces => "2",
            Self::FromMain => "3",
            Self::StartedByYou => "4",
            Self::StartedByClaude => "5",
            Self::Stopped => "6",
        }
    }

    pub(crate) fn matches(self, entry: &Entry) -> bool {
        let asked = match self {
            Self::Problems => entry.problem.is_some(),
            Self::FromWorkspaces => !entry.from_main,
            Self::FromMain => entry.from_main,
            Self::StartedByYou => entry.started_by == Some(AppStarter::User),
            Self::StartedByClaude => entry.started_by == Some(AppStarter::Agent),
            Self::Stopped => true,
        };

        asked && entry.stopped == (self == Self::Stopped)
    }
}

type Read = fn(&Entry, Option<&AppUsage>) -> Option<Value>;

fn words(text: &str) -> Option<Value> {
    (!text.is_empty()).then(|| Value::Text(text.to_lowercase()))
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

const fn resource(title: &'static str, of: Resource) -> Column {
    Column {
        title,
        kind: Kind::Resource(of),
    }
}

/// GPU is last so the other columns keep their place; it is drawn beside memory, where one is read.
const COLUMNS: [(Column, Read); 11] = [
    (text("App"), |entry, _| words(&entry.app.label)),
    (text("Port"), |entry, _| {
        entry.app.port.map(|port| Value::Number(port.into()))
    }),
    (text("Owner"), |entry, _| words(&entry.owner)),
    (text("Started by"), |entry, _| {
        crate::running::starter_name(entry.started_by).and_then(words)
    }),
    (number("Started at"), |entry, _| {
        entry.started_at_ms.map(Value::Number)
    }),
    (resource("CPU", Resource::Cpu), |_, used| {
        let cpu = used?.cpu_pct?.get();

        Some(Value::Number(cpu.max(0.0).to_bits()))
    }),
    (resource("Memory", Resource::Memory), |_, used| {
        used.map(|used| Value::Number(used.memory_kb))
    }),
    (number("Up for"), |_, used| {
        used.map(|used| Value::Number(used.up_seconds))
    }),
    (text("Status"), |entry, _| words(entry.app.state)),
    (text("Problem"), |entry, _| entry.problem.and_then(words)),
    (resource("GPU", Resource::Gpu), |_, used| {
        let gpu = used?.gpu_pct?.get();

        Some(Value::Number(gpu.max(0.0).to_bits()))
    }),
];

fn columns() -> [Column; 11] {
    COLUMNS.map(|(column, _)| column)
}

/// The resource column `at` shows, for its heading's icon.
pub(crate) fn resource_of(at: usize) -> Option<Resource> {
    COLUMNS.get(at)?.0.kind.resource()
}

pub(crate) fn headings(sort: &TableState) -> [(usize, String); 11] {
    let sorted = sort.table(&columns(), Vec::new()).sort;

    std::array::from_fn(|at| {
        let title = COLUMNS.get(at).map_or("", |(column, _)| column.title);
        let arrow = match sorted.filter(|sort| sort.column == at) {
            Some(sort) if sort.descending => " ↓",
            Some(_) => " ↑",
            None => "",
        };

        (at, format!("{title}{arrow}"))
    })
}

pub(crate) fn sort_by(sort: &mut TableState, column: usize) {
    sort.sort_by(&columns(), column);
}

pub(crate) fn sort_key(sort: &mut TableState, key: &ob_gui_api::Key, gpu: bool) {
    let columns = columns();
    // GPU is last, so a sort can't step onto it while it is hidden
    let shown = columns.len().saturating_sub(usize::from(!gpu));
    let shown = sort.table(columns.get(..shown).unwrap_or(&columns), Vec::new());
    sort.key(key, &shown);
}

pub(crate) fn sorted<'a>(
    sort: &TableState,
    entries: Vec<Entry>,
    used: impl Fn(&Entry) -> Option<&'a AppUsage>,
) -> Vec<Entry> {
    let rows = entries
        .iter()
        .enumerate()
        .map(|(at, entry)| TableRow {
            id: at.to_string(),
            cells: COLUMNS
                .iter()
                .map(|(_, read)| Cell {
                    value: read(entry, used(entry)),
                    text: String::new(),
                    token: Token::Ink,
                    hover: None,
                })
                .collect(),
        })
        .collect();
    let mut entries: Vec<Option<Entry>> = entries.into_iter().map(Some).collect();

    sort.table(&columns(), rows)
        .rows
        .iter()
        .filter_map(|row| entries.get_mut(row.id.parse::<usize>().ok()?)?.take())
        .collect()
}
