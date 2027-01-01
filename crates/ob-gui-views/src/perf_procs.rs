use std::collections::BTreeSet;

use ob_gui_api::{Key, KeyOutcome, Resource, Token, key_name};
use ob_proto::gui::perf::{PerfProc, PerfProcGroup, PerfSubagent, Procs};

use crate::fetch::Fetch;
use crate::key::ViewKey;
use crate::lines::{ViewLine, error_line};
use crate::perf_narrow::{Narrow, PROBLEM, problem_cell};
use crate::slot::Slot;
use crate::table::{Cell, Column, Kind, Row, Table, TableState};

/// Added only when a sample read a GPU, and last so a sort keeps its column when the reading comes or goes.
const GPU: Column = Column {
    title: "GPU",
    kind: Kind::Resource(Resource::Gpu),
};

const COLUMNS: [Column; 5] = [
    Column {
        title: "Process",
        kind: Kind::Text,
    },
    Column {
        title: "PID",
        kind: Kind::Number,
    },
    Column {
        title: "CPU",
        kind: Kind::Resource(Resource::Cpu),
    },
    Column {
        title: "Memory",
        kind: Kind::Resource(Resource::Memory),
    },
    Column {
        title: "Running for",
        kind: Kind::Number,
    },
];

#[derive(Debug, Default)]
pub(crate) struct ProcTree {
    procs: Slot<Procs>,
    open: BTreeSet<String>,
    state: TableState,
    pub(crate) narrow: Narrow,
}

impl ProcTree {
    pub(crate) fn refresh(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool {
        let before = (self.table(), self.notes(), self.footer());
        self.procs.refresh(fetch, key);

        before != (self.table(), self.notes(), self.footer())
    }

    fn reads_gpu(&self) -> bool {
        self.groups().iter().any(|group| group.gpu_pct.is_some())
    }

    fn groups(&self) -> &[PerfProcGroup] {
        self.procs.model().map_or(&[], |procs| &procs.groups)
    }

    pub(crate) fn table(&self) -> Table {
        let mut rows = Vec::new();
        for group in self.shown() {
            // A typed filter opens what it matched.
            let open = !self.narrow.query.is_empty() || self.open.contains(&group.name);
            rows.push(group_row(group, open));
            if open {
                push_members(group, &mut rows);
            }
        }
        let mut columns: Vec<Column> = COLUMNS.into_iter().chain([PROBLEM]).collect();
        if self.reads_gpu() {
            columns.push(GPU);
        } else {
            for row in &mut rows {
                row.cells.pop();
            }
        }

        self.state.table(&columns, rows)
    }

    /// The groups the filter keeps.
    fn shown(&self) -> impl Iterator<Item = &PerfProcGroup> {
        self.groups()
            .iter()
            .filter(|group| (!self.narrow.problems || group.note.is_some()) && self.matches(group))
    }

    fn matches(&self, group: &PerfProcGroup) -> bool {
        let mut members = Vec::new();
        push_members(group, &mut members);

        members
            .iter()
            .flat_map(|row| row.cells.iter().map(|cell| cell.text.as_str()))
            .chain([group.name.as_str()])
            .chain(group.note.as_deref())
            .any(|text| self.narrow.says(&[text]))
    }

    /// Groups with a problem, shown groups and all of them.
    pub(crate) fn counts(&self) -> (usize, usize, usize) {
        let groups = self.groups();

        (
            groups.iter().filter(|group| group.note.is_some()).count(),
            self.shown().count(),
            groups.len(),
        )
    }

    pub(crate) fn notes(&self) -> Vec<ViewLine> {
        let model = self.procs.model();
        let problem = model.and_then(|procs| procs.problem.as_deref());
        let mut out: Vec<ViewLine> = self
            .procs
            .error()
            .into_iter()
            .chain(problem)
            .map(error_line)
            .collect();
        if out.is_empty() && self.groups().is_empty() {
            let text = if model.is_none() {
                "Reading processes…"
            } else {
                "No processes sampled yet. The server samples every 10 s"
            };
            out.push(ViewLine::plain(text, Token::InkMuted));
        }

        out
    }

    pub(crate) fn footer(&self) -> Vec<ViewLine> {
        let groups = self.groups();
        if groups.is_empty() {
            return Vec::new();
        }
        let procs: i64 = groups.iter().map(|group| group.procs).sum();
        let cpu: f64 = groups.iter().map(|group| group.cpu_pct.get()).sum();
        let kb: f64 = groups.iter().map(|group| group.rss_kb.get()).sum();
        let gpu = groups
            .iter()
            .filter_map(|group| group.gpu_pct)
            .map(ob_proto::gui::Figure::get)
            .reduce(|sum, share| sum + share)
            .map_or_else(String::new, |share| {
                format!(" \u{b7} gpu {}", cpu_text(share))
            });

        vec![ViewLine::plain(
            format!(
                "total {} \u{b7} cpu {} \u{b7} {}{gpu}",
                count_text(procs),
                cpu_text(cpu),
                memory_text(kb)
            ),
            Token::InkMuted,
        )]
    }

    pub(crate) fn all_open(&self) -> bool {
        let groups = self.groups();

        !groups.is_empty() && groups.iter().all(|group| self.open.contains(&group.name))
    }

    pub(crate) fn toggle_all(&mut self) {
        if !self.narrow.query.is_empty() {
            return;
        }
        if self.all_open() {
            let selected = self.selected_group();
            self.open.clear();
            if let Some(name) = selected {
                self.state.select(group_id(&name));
            }
        } else {
            self.open = self
                .groups()
                .iter()
                .map(|group| group.name.clone())
                .collect();
        }
    }

    fn toggle(&mut self, name: &str) {
        if !self.narrow.query.is_empty() {
            return;
        }
        if !self.open.remove(name) {
            self.open.insert(name.to_owned());
        }
        self.state.select(group_id(name));
    }

    pub(crate) fn click(&mut self, id: &str) {
        let group = self
            .groups()
            .iter()
            .find(|group| group_id(&group.name) == id)
            .map(|group| group.name.clone());
        match group {
            Some(name) => self.toggle(&name),
            None => self.state.select(id),
        }
    }

    fn selected_group(&self) -> Option<String> {
        let table = self.table();
        let at = table.selected?;
        let above = table.rows.get(..=at)?;

        above.iter().rev().find_map(|row| {
            self.groups()
                .iter()
                .find(|group| group_id(&group.name) == row.id)
                .map(|group| group.name.clone())
        })
    }

    pub(crate) fn key(&mut self, key: &Key) -> KeyOutcome {
        match key_name(key).as_str() {
            " " => {
                if let Some(name) = self.selected_group() {
                    self.toggle(&name);
                }
            }
            "t" => self.toggle_all(),
            "j" | "k" | "up" | "down" | "g" | "G" => {
                let table = self.table();
                return self.state.key(key, &table);
            }
            _ => return KeyOutcome::Ignored,
        }

        KeyOutcome::Consumed
    }
}

fn group_id(name: &str) -> String {
    format!("group:{name}")
}

fn cell(text: impl Into<String>, token: Token) -> Cell {
    let text: String = text.into();

    Cell {
        value: None,
        text: text.chars().filter(|ch| !ch.is_control()).collect(),
        token,
        hover: None,
    }
}

fn group_row(group: &PerfProcGroup, open: bool) -> Row {
    let marker = if open { '\u{25be}' } else { '\u{25b8}' };
    let name = format!("{marker} {}", group.name);
    let token = if group.note.is_some() {
        Token::StatusAttention
    } else {
        Token::InkBright
    };
    let oldest = group.roots.iter().map(oldest).reduce(f64::max);

    Row {
        id: group_id(&group.name),
        cells: vec![
            cell(name, token),
            cell(count_text(group.procs), Token::InkMuted),
            cell(cpu_text(group.cpu_pct.get()), Token::Ink),
            cell(memory_text(group.rss_kb.get()), Token::Ink),
            cell(oldest.map_or_default(age_text), Token::InkMuted),
            problem_cell(group.note.as_deref()),
            gpu_cell(group.gpu_pct),
        ],
    }
}

fn push_members(group: &PerfProcGroup, into: &mut Vec<Row>) {
    for root in &group.roots {
        push_proc(&group.name, root, 1, into);
    }
    into.extend(
        group
            .subagents
            .iter()
            .map(|agent| subagent_row(&group.name, agent)),
    );
}

fn oldest(node: &PerfProc) -> f64 {
    node.children
        .iter()
        .map(oldest)
        .fold(node.elapsed_seconds.get(), f64::max)
}

fn push_proc(group: &str, node: &PerfProc, depth: usize, into: &mut Vec<Row>) {
    let name = if node.label.is_empty() {
        &node.comm
    } else {
        &node.label
    };

    into.push(Row {
        id: format!("proc:{group}:{}", node.pid),
        cells: vec![
            cell(format!("{}{name}", "    ".repeat(depth)), Token::Ink),
            cell(node.pid.to_string(), Token::InkMuted),
            cell(cpu_text(node.cpu_pct.get()), Token::Ink),
            cell(memory_text(node.rss_kb.get()), Token::Ink),
            cell(age_text(node.elapsed_seconds.get()), Token::InkMuted),
            problem_cell(None),
            gpu_cell(node.gpu_pct),
        ],
    });
    for child in &node.children {
        push_proc(group, child, depth.saturating_add(1), into);
    }
}

fn subagent_row(group: &str, agent: &PerfSubagent) -> Row {
    let kind = if agent.kind.is_empty() {
        "agent"
    } else {
        &agent.kind
    };
    let blank = || cell("", Token::InkMuted);

    Row {
        id: format!("subagent:{group}:{}", agent.id),
        cells: vec![
            cell(format!("    subagent {kind} {}", agent.id), Token::InkMuted),
            blank(),
            blank(),
            blank(),
            blank(),
            problem_cell(None),
            blank(),
        ],
    }
}

fn gpu_cell(share: Option<ob_proto::gui::Figure>) -> Cell {
    cell(
        share.map_or_else(String::new, |share| cpu_text(share.get())),
        Token::Ink,
    )
}

fn count_text(procs: i64) -> String {
    format!("{procs} {}", if procs == 1 { "proc" } else { "procs" })
}

#[must_use]
pub fn cpu_text(percent: f64) -> String {
    if percent >= 10.0 {
        format!("{percent:.0}%")
    } else {
        format!("{percent:.1}%")
    }
}

#[must_use]
pub fn memory_text(kb: f64) -> String {
    if kb >= 1024.0 * 1024.0 {
        format!("{:.1}G", kb / 1024.0 / 1024.0)
    } else if kb >= 1024.0 {
        format!("{:.0}M", kb / 1024.0)
    } else {
        format!("{kb:.0}K")
    }
}

fn age_text(seconds: f64) -> String {
    let seconds = std::time::Duration::try_from_secs_f64(seconds)
        .unwrap_or_default()
        .as_secs();
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3_600, seconds / 60);
    if days > 0 {
        format!("{days}d {}h", hours % 24)
    } else if hours > 0 {
        format!("{hours}h {}m", minutes % 60)
    } else if minutes > 0 {
        format!("{minutes}m")
    } else {
        format!("{seconds}s")
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::fetch::FetchError;

    const PROCS: &str = include_str!("../../../proto/fixtures/gui/gui-procs.full.json");

    struct Body(String);

    impl Fetch for Body {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.clone())
        }
    }

    fn tree() -> ProcTree {
        let mut tree = ProcTree::default();
        tree.refresh(&Body(PROCS.to_owned()), &ViewKey::Procs);
        tree
    }

    fn press(tree: &mut ProcTree, names: &[&str]) {
        for name in names {
            let key = Key {
                name: (*name).to_owned(),
                modifiers: Modifiers::NONE,
            };
            assert_eq!(tree.key(&key), KeyOutcome::Consumed, "{name}");
        }
    }

    fn shown(tree: &ProcTree) -> Vec<String> {
        tree.table()
            .rows
            .iter()
            .map(|row| {
                let texts: Vec<_> = row.cells.iter().map(|cell| cell.text.as_str()).collect();
                texts.join("|")
            })
            .collect()
    }

    #[test]
    fn an_open_group_shows_its_tree_with_each_figure() {
        let mut tree = tree();

        press(&mut tree, &["j", "j", "space"]);

        assert_eq!(
            shown(&tree),
            [
                "\u{25b8} lost|3 procs|1.0%|200K||stray session: the live one does not reach it",
                "\u{25be} busy|3 procs|90%|200K|2h 0m|",
                "    node 1|1|2.0%|100K|2h 0m|",
                "        node 3|3|50%|100K|40s|",
                "        node 2|2|1.0%|100K|1m|",
                "    subagent Explore a1|||||",
                "\u{25b8} calm|3 procs|5.0%|200K||",
            ]
        );
    }

    #[rstest]
    #[case::one_opens(&["g", "j", "space"], 7)]
    #[case::one_closes_again(&["g", "j", "space", "space"], 3)]
    #[case::closes_from_a_child(&["g", "j", "space", "j", "j", "space"], 3)]
    #[case::all_open(&["t"], 7)]
    #[case::all_close(&["t", "t"], 3)]
    #[case::all_opens_the_rest(&["g", "j", "space", "t"], 7)]
    fn keys_open_and_close_groups(#[case] keys: &[&str], #[case] rows: usize) {
        let mut tree = tree();

        press(&mut tree, keys);

        assert_eq!(tree.table().rows.len(), rows);
    }

    #[test]
    fn a_click_toggles_a_group_and_only_selects_a_process() {
        let mut tree = tree();

        tree.click("group:busy");
        tree.click("proc:busy:3");

        let table = tree.table();
        assert_eq!((table.rows.len(), table.selected), (7, Some(3)));
    }

    #[test]
    fn closing_all_leaves_the_selection_on_its_group() {
        let mut tree = tree();

        tree.click("group:busy");
        tree.click("proc:busy:3");
        press(&mut tree, &["t", "t"]);

        assert_eq!(tree.table().selected, Some(1));
    }

    #[test]
    fn a_new_sample_redraws_only_when_the_words_change() {
        let mut tree = tree();
        let later = PROCS.replace("\"at\": 700", "\"at\": 710");
        let busier = PROCS.replace("\"cpuPct\": 90", "\"cpuPct\": 95");

        let same = tree.refresh(&Body(later), &ViewKey::Procs);
        let changed = tree.refresh(&Body(busier), &ViewKey::Procs);

        assert_eq!((same, changed), (false, true));
    }

    #[test]
    fn a_read_without_running_times_still_parses() {
        let older: Vec<&str> = PROCS
            .lines()
            .filter(|line| !line.contains("elapsedSeconds"))
            .collect();
        let mut tree = ProcTree::default();

        tree.refresh(&Body(older.join("\n")), &ViewKey::Procs);

        assert_eq!(tree.table().rows.is_empty(), false);
    }
}
