use std::collections::{BTreeMap, BTreeSet};

use ob_gui_api::Token;
use ob_gui_api::metrics::graph::{GAP_X, GAP_Y, MARGIN, NODE_W, node_height};
use ob_proto::gui::{FinishedBlocker, WorkRow, WorkStatus, Worklist};
use ob_worklist::{key_of, row_priority, row_repos};

use crate::armada_card::Facts;
use crate::lines::Span;
use crate::work_people::{owner_span, pr_span, reviewer_span};
use crate::work_picks::Members;
use crate::work_table::{LOWEST_PRIORITY, status_span};
use crate::worklist::Row;

const MIN_GRID_COLUMNS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeKind {
    Waits,
    Finished,
    Guess,
}

impl EdgeKind {
    pub const ALL: [Self; 3] = [Self::Waits, Self::Finished, Self::Guess];

    #[must_use]
    pub const fn legend(self) -> &'static str {
        match self {
            Self::Waits => "Waiting on it",
            Self::Finished => "Finished, no longer in the way",
            Self::Guess => "Guess, not confirmed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphEdge {
    pub from: usize,
    pub to: usize,
    pub kind: EdgeKind,
    pub on_chain: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphNode {
    pub id: String,
    pub title: String,
    pub state: Span,
    pub priority: Option<Span>,
    pub facts: Vec<(&'static str, Span)>,
    pub progress: Option<String>,
    pub bar: Vec<Token>,
    pub faded: bool,
    pub selected: bool,
    /// The item an armada finishes first: lime, and marked "focus".
    pub focus: bool,
    pub left: f32,
    pub top: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphFrame {
    pub title: String,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub frames: Vec<GraphFrame>,
    pub node: (f32, f32),
    pub width: f32,
    pub height: f32,
}

fn offset(index: usize, size: f32, gap: f32) -> f32 {
    let steps = f32::from(u16::try_from(index).unwrap_or(u16::MAX));

    steps.mul_add(size + gap, MARGIN)
}

fn unlisted_finished<'model>(rows: &[Row<'model>]) -> Vec<&'model FinishedBlocker> {
    let mut seen: BTreeSet<String> = rows.iter().map(|row| key_of(row.work)).collect();

    rows.iter()
        .flat_map(|row| &row.work.finished_blockers)
        .filter(|blocker| seen.insert(blocker.id.clone()))
        .collect()
}

fn links(rows: &[Row<'_>], finished: &[&FinishedBlocker]) -> Vec<GraphEdge> {
    let at: BTreeMap<String, usize> = rows
        .iter()
        .map(|row| key_of(row.work))
        .chain(finished.iter().map(|blocker| blocker.id.clone()))
        .enumerate()
        .map(|(index, key)| (key, index))
        .collect();
    let mut seen = BTreeSet::new();
    let mut edges = Vec::new();

    for (to, row) in rows.iter().enumerate() {
        let finished = row.work.finished_blockers.iter().map(|blocker| &blocker.id);
        let blockers = row
            .work
            .blocked_by
            .iter()
            .chain(finished)
            .map(|key| (key, false));
        let guesses = row.work.guesses.iter().map(|guess| (&guess.id, true));
        for (key, guessed) in blockers.chain(guesses) {
            let Some(&from) = at.get(key) else {
                continue;
            };
            if from == to || !seen.insert((from, to)) {
                continue;
            }
            let done = rows
                .get(from)
                .is_none_or(|blocker| matches!(blocker.work.status, WorkStatus::Done));
            let kind = match (guessed, done) {
                (true, _) => EdgeKind::Guess,
                (false, true) => EdgeKind::Finished,
                (false, false) => EdgeKind::Waits,
            };
            edges.push(GraphEdge {
                from,
                to,
                kind,
                on_chain: false,
            });
        }
    }

    edges
}

fn neighbours(edges: &[GraphEdge], count: usize, downstream: bool) -> Vec<Vec<usize>> {
    let mut near = vec![Vec::new(); count];
    for edge in edges {
        let (at, other) = if downstream {
            (edge.from, edge.to)
        } else {
            (edge.to, edge.from)
        };
        if let Some(list) = near.get_mut(at) {
            list.push(other);
        }
    }

    near
}

fn depths(before: &[Vec<usize>]) -> Vec<usize> {
    let mut depth: Vec<Option<usize>> = vec![None; before.len()];
    let mut open = vec![false; before.len()];
    for start in 0..before.len() {
        let mut stack = vec![start];
        while let Some(&node) = stack.last() {
            if depth.get(node).copied().flatten().is_some() {
                stack.pop();
                continue;
            }
            if let Some(mark) = open.get_mut(node) {
                *mark = true;
            }
            let blockers = before.get(node).map_or(&[][..], Vec::as_slice);
            let pending = blockers.iter().copied().find(|&blocker| {
                depth.get(blocker).copied().flatten().is_none()
                    && !open.get(blocker).copied().unwrap_or(true)
            });
            if let Some(blocker) = pending {
                stack.push(blocker);
                continue;
            }
            let found = blockers
                .iter()
                .filter_map(|&blocker| depth.get(blocker).copied().flatten())
                .map(|above| above.saturating_add(1))
                .max()
                .unwrap_or(0);
            if let Some(slot) = depth.get_mut(node) {
                *slot = Some(found);
            }
            stack.pop();
        }
    }

    depth.into_iter().map(Option::unwrap_or_default).collect()
}

fn mean_y(places: &[(f32, f32)], blockers: &[usize]) -> f32 {
    let (sum, count) = blockers
        .iter()
        .filter_map(|&blocker| places.get(blocker))
        .fold((0.0_f32, 0.0_f32), |(sum, count), place| {
            (sum + place.1, count + 1.0)
        });

    if count > 0.0 { sum / count } else { f32::MAX }
}

pub(crate) fn places(edges: &[GraphEdge], count: usize, size: (f32, f32)) -> Vec<(f32, f32)> {
    let before = neighbours(edges, count, false);
    let depth = depths(&before);
    let linked: BTreeSet<usize> = edges.iter().flat_map(|edge| [edge.from, edge.to]).collect();
    let mut columns: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &node in &linked {
        let column = depth.get(node).copied().unwrap_or_default();
        columns.entry(column).or_default().push(node);
    }

    let mut places = vec![(0.0_f32, 0.0_f32); count];
    let mut tallest = 0;
    for (&column, members) in &mut columns {
        members.sort_by(|&left, &right| {
            let at = |node: usize| mean_y(&places, before.get(node).map_or(&[], Vec::as_slice));
            at(left).total_cmp(&at(right)).then(left.cmp(&right))
        });
        for (slot, &node) in members.iter().enumerate() {
            if let Some(place) = places.get_mut(node) {
                *place = (offset(column, size.0, GAP_X), offset(slot, size.1, GAP_Y));
            }
        }
        tallest = tallest.max(members.len());
    }

    let across = columns
        .last_key_value()
        .map_or(0, |(&column, _)| column.saturating_add(1))
        .max(MIN_GRID_COLUMNS);
    let alone = (0..count).filter(|node| !linked.contains(node));
    for (slot, node) in alone.enumerate() {
        let column = slot.checked_rem(across).unwrap_or_default();
        let row = slot.checked_div(across).unwrap_or_default();
        if let Some(place) = places.get_mut(node) {
            *place = (
                offset(column, size.0, GAP_X),
                offset(tallest.saturating_add(row), size.1, GAP_Y),
            );
        }
    }

    places
}

fn reach(near: &[Vec<usize>], from: usize) -> BTreeSet<usize> {
    let mut reached = BTreeSet::from([from]);
    let mut queue = vec![from];
    while let Some(node) = queue.pop() {
        for &next in near.get(node).map_or(&[][..], Vec::as_slice) {
            if reached.insert(next) {
                queue.push(next);
            }
        }
    }

    reached
}

pub(crate) fn mark_chain(edges: &mut [GraphEdge], count: usize, selected: usize) {
    let below = reach(&neighbours(edges, count, true), selected);
    let above = reach(&neighbours(edges, count, false), selected);
    for edge in edges {
        edge.on_chain = [&below, &above]
            .iter()
            .any(|side| side.contains(&edge.from) && side.contains(&edge.to));
    }
}

fn or_else(span: Span, empty: &str) -> Span {
    if span.text.is_empty() {
        Span::new(empty, Token::InkMuted)
    } else {
        span
    }
}

pub(crate) fn priority_span(work: &WorkRow) -> Option<Span> {
    Some(row_priority(work))
        .filter(|level| *level <= LOWEST_PRIORITY)
        .map(|level| Span::new(format!("P{level}"), Token::InkMuted))
}

fn subtasks(work: &WorkRow) -> Option<String> {
    work.subtask_progress
        .map(|progress| format!("{}/{}", progress.done, progress.total))
}

fn facts(list: &Worklist, work: &WorkRow, members: &Members) -> Facts {
    let armada = row_repos(work)
        .into_iter()
        .find_map(|repo| members.get(&format!("{repo}#{}", work.id)));
    let owned = [
        ("Owner", owner_span(work)),
        ("PR", or_else(pr_span(work), "No PR")),
        (
            "Reviewer",
            or_else(reviewer_span(work, &list.viewers), "No reviewer"),
        ),
    ];

    owned
        .into_iter()
        .chain(armada.into_iter().flat_map(|(name, state)| {
            [
                ("Armada", Span::new(name.as_str(), Token::Ink)),
                ("Item", state.clone()),
            ]
        }))
        .collect()
}

fn node(row: &Row<'_>, facts: Facts, place: (f32, f32), selected: bool) -> GraphNode {
    let work = row.work;

    GraphNode {
        id: work.id.clone(),
        title: work.title.clone(),
        state: status_span(row),
        priority: priority_span(work),
        facts,
        progress: subtasks(work),
        bar: Vec::new(),
        faded: matches!(work.status, WorkStatus::Done),
        selected,
        focus: false,
        left: place.0,
        top: place.1,
    }
}

fn finished_node(blocker: &FinishedBlocker, place: (f32, f32)) -> GraphNode {
    let id = blocker
        .id
        .rsplit_once('#')
        .map_or(blocker.id.as_str(), |(_, number)| number);

    GraphNode {
        id: id.to_owned(),
        title: blocker.title.clone(),
        state: Span::new("Done", Token::InkMuted),
        priority: None,
        facts: Vec::new(),
        progress: None,
        bar: Vec::new(),
        faded: true,
        selected: false,
        focus: false,
        left: place.0,
        top: place.1,
    }
}

pub(crate) fn graph(
    list: &Worklist,
    rows: &[Row<'_>],
    selected: usize,
    members: &Members,
) -> WorkGraph {
    let cards: Vec<Facts> = rows
        .iter()
        .map(|row| facts(list, row.work, members))
        .collect();
    let tallest = rows
        .iter()
        .zip(&cards)
        .map(|(row, facts)| {
            facts
                .len()
                .saturating_add(usize::from(row.work.subtask_progress.is_some()))
        })
        .max()
        .unwrap_or_default();
    let size = (NODE_W, node_height(tallest));
    let finished = unlisted_finished(rows);
    let count = rows.len().saturating_add(finished.len());
    let mut edges = links(rows, &finished);
    let places = places(&edges, count, size);
    mark_chain(&mut edges, count, selected);
    let listed = rows
        .iter()
        .zip(&places)
        .zip(cards)
        .enumerate()
        .map(|(index, ((row, &place), facts))| node(row, facts, place, index == selected));
    let done = finished
        .iter()
        .zip(places.iter().skip(rows.len()))
        .map(|(blocker, &place)| finished_node(blocker, place));
    let nodes: Vec<GraphNode> = listed.chain(done).collect();
    let width = nodes
        .iter()
        .fold(0.0_f32, |most, node| most.max(node.left + NODE_W + MARGIN));
    let height = nodes
        .iter()
        .fold(0.0_f32, |most, node| most.max(node.top + size.1 + MARGIN));

    WorkGraph {
        nodes,
        edges,
        frames: Vec::new(),
        node: size,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::*;
    use crate::worklist::ready_of;

    fn row(id: &str, status: &str, blocked_by: &[&str]) -> Value {
        json!({
            "repo": "app", "id": id, "title": id, "url": "", "status": status,
            "labels": [], "blockedBy": blocked_by, "updatedAt": "",
        })
    }

    fn drawn(rows: &[Value], selected: usize) -> WorkGraph {
        let list: Worklist =
            serde_json::from_value(json!({"at": 0, "rows": rows, "notes": []})).unwrap();
        let shown: Vec<Row<'_>> = list
            .rows
            .iter()
            .map(|work: &WorkRow| Row {
                work,
                ready: ready_of(work),
                viewers: &list.viewers,
            })
            .collect();

        graph(&list, &shown, selected, &Members::new())
    }

    fn at(graph: &WorkGraph) -> Vec<(f32, f32)> {
        graph
            .nodes
            .iter()
            .map(|node| (node.left, node.top))
            .collect()
    }

    #[rstest]
    #[case::a_chain_runs_left_to_right(
        vec![row("1", "todo", &["app#2"]), row("2", "todo", &[])],
        vec![(344.0, 28.0), (28.0, 28.0)]
    )]
    #[case::the_longest_path_wins(
        vec![row("1", "todo", &[]), row("2", "todo", &["app#1"]), row("3", "todo", &["app#1", "app#2"])],
        vec![(28.0, 28.0), (344.0, 28.0), (660.0, 28.0)]
    )]
    #[case::a_cycle_still_places_both(
        vec![row("1", "todo", &["app#2"]), row("2", "todo", &["app#1"])],
        vec![(344.0, 28.0), (28.0, 28.0)]
    )]
    #[case::unlinked_tickets_sit_below(
        vec![row("1", "todo", &[]), row("2", "todo", &[]), row("3", "todo", &["app#2"])],
        vec![(28.0, 192.0), (28.0, 28.0), (344.0, 28.0)]
    )]
    fn columns_follow_the_blockers(#[case] rows: Vec<Value>, #[case] want: Vec<(f32, f32)>) {
        assert_eq!(at(&drawn(&rows, 0)), want);
    }

    #[test]
    fn a_ticket_in_an_armada_names_it_and_its_item_state() {
        let list: Worklist = serde_json::from_value(
            json!({"at": 0, "rows": [row("1", "todo", &[]), row("2", "todo", &[])], "notes": []}),
        )
        .unwrap();
        let shown: Vec<Row<'_>> = list
            .rows
            .iter()
            .map(|work| Row {
                work,
                ready: ready_of(work),
                viewers: &list.viewers,
            })
            .collect();
        let member = (
            "night".to_owned(),
            Span::new("Running", Token::StatusRunning),
        );

        let got = graph(
            &list,
            &shown,
            0,
            &Members::from([("app#1".to_owned(), member)]),
        );

        let facts: Vec<Vec<(&str, &str)>> = got
            .nodes
            .iter()
            .map(|node| {
                node.facts
                    .iter()
                    .filter(|(label, _)| matches!(*label, "Armada" | "Item"))
                    .map(|(label, value)| (*label, value.text.as_str()))
                    .collect()
            })
            .collect();
        assert_eq!(
            facts,
            [vec![("Armada", "night"), ("Item", "Running")], vec![]]
        );
    }

    #[test]
    fn edges_say_waiting_finished_or_guessed() {
        let mut guessed = row("4", "todo", &["app#1", "app#2", "app#9"]);
        guessed["guesses"] = json!([{"id": "app#3", "quote": "after #3"}]);
        let got = drawn(
            &[
                row("1", "done", &[]),
                row("2", "todo", &[]),
                row("3", "todo", &[]),
                guessed,
            ],
            0,
        );

        let kinds: Vec<(usize, usize, EdgeKind)> = got
            .edges
            .iter()
            .map(|edge| (edge.from, edge.to, edge.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                (0, 3, EdgeKind::Finished),
                (1, 3, EdgeKind::Waits),
                (2, 3, EdgeKind::Guess),
            ]
        );
        let faded: Vec<bool> = got.nodes.iter().map(|node| node.faded).collect();
        assert_eq!(faded, [true, false, false, false]);
    }

    #[test]
    fn the_chain_of_the_selected_ticket_is_marked() {
        let rows = vec![
            row("1", "todo", &[]),
            row("2", "todo", &["app#1"]),
            row("3", "todo", &["app#2"]),
            row("4", "todo", &["app#1"]),
        ];

        let chain: Vec<bool> = drawn(&rows, 1)
            .edges
            .iter()
            .map(|edge| edge.on_chain)
            .collect();

        assert_eq!(chain, [true, true, false]);
    }

    #[test]
    fn a_finished_blocker_with_no_row_is_one_faded_node() {
        let done = json!([{"id": "app#9", "title": "Schema", "url": "u9"}]);
        let mut first = row("1", "todo", &[]);
        first["finishedBlockers"] = done.clone();
        let mut second = row("2", "todo", &[]);
        second["finishedBlockers"] = done;

        let got = drawn(&[first, second], 0);

        let extra: Vec<_> = got
            .nodes
            .iter()
            .skip(2)
            .map(|node| (node.id.as_str(), node.title.as_str(), node.faded))
            .collect();
        let edges: Vec<_> = got
            .edges
            .iter()
            .map(|edge| (edge.from, edge.to, edge.kind))
            .collect();

        assert_eq!(extra, [("9", "Schema", true)]);
        assert_eq!(
            edges,
            [(2, 0, EdgeKind::Finished), (2, 1, EdgeKind::Finished)]
        );
    }

    #[test]
    fn a_node_shows_priority_people_pr_and_subtask_progress() {
        let mut parent = row("1", "todo", &[]);
        parent["priority"] = json!(1);
        parent["owner"] = json!("dana");
        parent["subtaskProgress"] = json!({"done": 3, "total": 4});
        let mut first = row("2", "done", &[]);
        first["parent"] = json!("app#1");
        let mut second = row("3", "todo", &[]);
        second["parent"] = json!("app#1");

        let got = drawn(&[parent, first, second], 0);
        let node = &got.nodes[0];

        assert_eq!(
            node.priority.as_ref().map(|span| span.text.as_str()),
            Some("P1")
        );
        let facts: Vec<(&str, &str)> = node
            .facts
            .iter()
            .map(|(label, span)| (*label, span.text.as_str()))
            .collect();
        assert_eq!(
            facts,
            [
                ("Owner", "dana"),
                ("PR", "No PR"),
                ("Reviewer", "No reviewer")
            ]
        );
        assert_eq!(node.progress.as_deref(), Some("3/4"));
        assert_eq!(got.nodes[1].progress, None);
    }
}
