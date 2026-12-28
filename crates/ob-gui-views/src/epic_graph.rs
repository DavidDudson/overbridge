use std::collections::{BTreeMap, BTreeSet};

use ob_gui_api::Token;
use ob_gui_api::metrics::graph::{EPIC_NODE_H, EPIC_NODE_W, FRAME_HEAD, GAP_Y, MARGIN};
use ob_proto::gui::{ReviewerState, WorkLevel, WorkPr, WorkPrState, WorkRow, WorkStatus, Worklist};
use ob_worklist::{age, key_of};

use crate::lines::Span;
use crate::work_graph::{
    EdgeKind, GraphEdge, GraphFrame, GraphNode, WorkGraph, mark_chain, places,
};
use crate::work_groups::epic_key;
use crate::work_people::{is_viewer, name_of, pr_state, review_word};
use crate::worklist::{Ready, Row, epic_text, ready_of};

pub(crate) fn epic_of(work: &WorkRow) -> Option<String> {
    let key = match work.level {
        Some(WorkLevel::Initiative) => String::new(),
        Some(WorkLevel::Epic) => key_of(work),
        _ => epic_key(work).to_owned(),
    };

    (!key.is_empty()).then_some(key)
}

fn initiative_of<'model>(members: &[&'model WorkRow]) -> Option<&'model str> {
    members
        .iter()
        .filter(|work| matches!(work.level, Some(WorkLevel::Epic)))
        .chain(members)
        .find_map(|work| work.initiative.as_deref())
}

pub(crate) fn initiatives(list: &Worklist) -> Vec<(String, String)> {
    let mut epics: BTreeMap<String, Vec<&WorkRow>> = BTreeMap::new();
    for work in &list.rows {
        if let Some(epic) = epic_of(work) {
            epics.entry(epic).or_default().push(work);
        }
    }

    epics
        .values()
        .filter_map(|members| initiative_of(members))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|key| {
            let title = list
                .rows
                .iter()
                .filter(|work| work.initiative.as_deref() == Some(key))
                .find_map(|work| work.initiative_title.as_deref());

            (key.to_owned(), title.unwrap_or(key).to_owned())
        })
        .collect()
}

struct Epic<'model> {
    key: String,
    members: Vec<&'model WorkRow>,
}

impl<'model> Epic<'model> {
    fn head(&self) -> Option<&'model WorkRow> {
        self.members
            .iter()
            .copied()
            .find(|work| matches!(work.level, Some(WorkLevel::Epic)))
    }

    fn tasks(&self) -> impl Iterator<Item = &'model WorkRow> {
        self.members
            .iter()
            .copied()
            .filter(|work| !matches!(work.level, Some(WorkLevel::Epic)))
    }

    fn initiative(&self) -> Option<&'model str> {
        initiative_of(&self.members)
    }

    fn title(&self) -> String {
        self.head()
            .map(|work| work.title.as_str())
            .or_else(|| {
                self.members
                    .iter()
                    .find_map(|work| work.epic_title.as_deref())
            })
            .or_else(|| self.members.first().map(|work| epic_text(work)))
            .unwrap_or_default()
            .to_owned()
    }

    fn id(&self) -> String {
        match (self.head(), self.key.split_once('#')) {
            (Some(work), _) => work.id.clone(),
            (None, Some((_, number))) => format!("#{number}"),
            (None, None) => self.key.clone(),
        }
    }

    fn done(&self) -> bool {
        self.members
            .iter()
            .all(|work| matches!(work.status, WorkStatus::Done))
    }
}

fn waits_on_you(work: &WorkRow, needs_you: &BTreeSet<String>) -> bool {
    needs_you.contains(&work.url) || needs_you.contains(&work.id)
}

fn state(epic: &Epic<'_>, needs_you: &BTreeSet<String>) -> Span {
    let need = epic
        .members
        .iter()
        .filter(|work| waits_on_you(work, needs_you))
        .count();
    let free = epic
        .tasks()
        .filter(|work| matches!(ready_of(work), Ready::Yes))
        .count();

    if need > 0 {
        let verb = if need == 1 { "needs" } else { "need" };
        Span::new(format!("{need} {verb} you"), Token::StatusAttention)
    } else if epic
        .tasks()
        .any(|work| matches!(work.status, WorkStatus::InProgress))
    {
        Span::new("Working", Token::StatusRunning)
    } else if free > 0 {
        Span::new(format!("{free} can start"), Token::StatusDone)
    } else if epic.done() {
        Span::new("Done", Token::InkMuted)
    } else {
        Span::new("Waiting", Token::InkMuted)
    }
}

fn owners(epic: &Epic<'_>) -> Span {
    let mut names = BTreeSet::new();
    let mut unowned = 0_usize;
    for work in epic.tasks() {
        match &work.owner {
            Some(owner) => {
                names.insert(owner.as_str());
            }
            None if !matches!(work.status, WorkStatus::Done) => unowned = unowned.saturating_add(1),
            None => {}
        }
    }
    let mut parts: Vec<String> = names.into_iter().map(str::to_owned).collect();
    if unowned > 0 && !parts.is_empty() {
        parts.push(format!("{unowned} with no owner"));
    }

    if parts.is_empty() {
        Span::new("No one", Token::InkMuted)
    } else {
        Span::new(parts.join(", "), Token::Ink)
    }
}

fn pulls<'model>(epic: &Epic<'model>) -> Vec<&'model WorkPr> {
    let mut seen = BTreeSet::new();

    epic.members
        .iter()
        .filter_map(|work| work.pr.as_ref())
        .filter(|pr| seen.insert(pr.url.as_str()))
        .collect()
}

const fn open(pr: &WorkPr) -> bool {
    matches!(pr.state, WorkPrState::Open | WorkPrState::Draft)
}

fn pr_summary(pulls: &[&WorkPr]) -> Span {
    let open: Vec<&WorkPr> = pulls.iter().copied().filter(|pr| open(pr)).collect();
    if open.is_empty() {
        return if pulls.is_empty() {
            Span::new("None", Token::InkMuted)
        } else {
            Span::new(format!("{} merged", pulls.len()), Token::InkMuted)
        };
    }
    let count = |word: &str| open.iter().filter(|pr| pr_state(pr).0 == word).count();
    let (failed, conflict) = (count("checks failed"), count("conflict"));
    let (note, token) = if failed > 0 {
        (format!(", {failed} failing"), Token::StatusFailed)
    } else if conflict > 0 {
        (format!(", {conflict} conflict"), Token::StatusAttention)
    } else if count("checks passed") == open.len() {
        (", checks passed".to_owned(), Token::StatusDone)
    } else {
        (String::new(), Token::Ink)
    };

    Span::new(format!("{} open{note}", open.len()), token)
}

const fn waiting_rank(state: ReviewerState) -> Option<u8> {
    match state {
        ReviewerState::Reapprove => Some(0),
        ReviewerState::Changes => Some(1),
        ReviewerState::Requested => Some(2),
        ReviewerState::Approved | ReviewerState::Commented | ReviewerState::Unknown => None,
    }
}

fn review_summary(pulls: &[&WorkPr], viewers: &[String]) -> Span {
    let open: Vec<&&WorkPr> = pulls.iter().filter(|pr| open(pr)).collect();
    let reviewers = || open.iter().flat_map(|pr| &pr.reviewers);
    let unresolved: usize = open.iter().map(|pr| pr.unresolved.len()).sum();
    let lead = reviewers()
        .filter_map(|reviewer| {
            waiting_rank(reviewer.state).map(|rank| {
                (
                    rank,
                    !is_viewer(viewers, &reviewer.login),
                    reviewer.login.as_str(),
                    reviewer.state,
                )
            })
        })
        .min_by_key(|&(rank, other, login, _)| (rank, other, login));
    let (mut text, token) = if let Some((_, _, login, state)) = lead {
        let count = reviewers()
            .filter(|reviewer| reviewer.login == login && reviewer.state == state)
            .count();
        let (word, token) = review_word(state);
        (
            format!("{}, {word} {count}", name_of(viewers, login)),
            token,
        )
    } else {
        let total = reviewers().count();
        let approved = reviewers()
            .filter(|reviewer| matches!(reviewer.state, ReviewerState::Approved))
            .count();
        match total {
            0 => ("None".to_owned(), Token::InkMuted),
            _ => (format!("{approved} of {total} approved"), Token::Ink),
        }
    };
    if unresolved > 0 {
        text = format!("{text} · {unresolved} open");
    }

    Span::new(text, token)
}

fn bar(epic: &Epic<'_>, needs_you: &BTreeSet<String>) -> Vec<Token> {
    epic.tasks()
        .map(|work| match work.status {
            WorkStatus::Done => Token::StatusDone,
            _other if waits_on_you(work, needs_you) => Token::StatusAttention,
            WorkStatus::InProgress => Token::StatusRunning,
            WorkStatus::Todo | WorkStatus::Blocked | WorkStatus::Unknown => Token::Line,
        })
        .collect()
}

fn finished(epic: &Epic<'_>) -> Span {
    if let Some(progress) = epic.members.iter().find_map(|work| work.epic_progress) {
        return Span::new(
            format!("{} of {}", progress.done, progress.total),
            Token::Ink,
        );
    }
    let total = epic.tasks().count();
    if total == 0 {
        return Span::new("Unknown", Token::InkMuted);
    }
    let done = epic
        .tasks()
        .filter(|work| matches!(work.status, WorkStatus::Done))
        .count();

    Span::new(format!("{done} of {total}"), Token::Ink)
}

fn updated(epic: &Epic<'_>, now_ms: i64) -> String {
    epic.members
        .iter()
        .map(|work| work.updated_at.as_str())
        .max()
        .map_or_default(|at| age(at, now_ms))
}

const fn weight(kind: EdgeKind) -> u8 {
    match kind {
        EdgeKind::Guess => 0,
        EdgeKind::Finished => 1,
        EdgeKind::Waits => 2,
    }
}

fn links(list: &Worklist, epics: &[Epic<'_>]) -> Vec<GraphEdge> {
    let index: BTreeMap<&str, usize> = epics
        .iter()
        .enumerate()
        .map(|(at, epic)| (epic.key.as_str(), at))
        .collect();
    let homes: BTreeMap<String, (usize, bool)> = list
        .rows
        .iter()
        .filter_map(|work| {
            let at = *index.get(epic_of(work)?.as_str())?;
            Some((key_of(work), (at, matches!(work.status, WorkStatus::Done))))
        })
        .collect();
    let mut found: BTreeMap<(usize, usize), EdgeKind> = BTreeMap::new();
    for work in &list.rows {
        let Some(&(to, _)) = homes.get(&key_of(work)) else {
            continue;
        };
        let real = work.blocked_by.iter().map(|key| (key, false));
        let guessed = work.guesses.iter().map(|guess| (&guess.id, true));
        for (key, guess) in real.chain(guessed) {
            let Some(&(from, done)) = homes.get(key).filter(|(from, _)| *from != to) else {
                continue;
            };
            let kind = match (guess, done) {
                (true, _) => EdgeKind::Guess,
                (false, true) => EdgeKind::Finished,
                (false, false) => EdgeKind::Waits,
            };
            let seen = found.entry((from, to)).or_insert(kind);
            if weight(kind) > weight(*seen) {
                *seen = kind;
            }
        }
    }

    found
        .into_iter()
        .map(|((from, to), kind)| GraphEdge {
            from,
            to,
            kind,
            on_chain: false,
        })
        .collect()
}

fn gather<'model>(
    list: &'model Worklist,
    shown: &[Row<'_>],
    initiative: Option<&str>,
) -> Vec<Epic<'model>> {
    let mut keys: Vec<String> = Vec::new();
    for key in shown.iter().filter_map(|row| epic_of(row.work)) {
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    let mut epics: Vec<Epic<'model>> = keys
        .into_iter()
        .map(|key| Epic {
            members: list
                .rows
                .iter()
                .filter(|work| epic_of(work).as_deref() == Some(key.as_str()))
                .collect(),
            key,
        })
        .filter(|epic| initiative.is_none_or(|wanted| epic.initiative() == Some(wanted)))
        .collect();
    epics.sort_by_key(|epic| {
        let held = epic.initiative().map(str::to_owned);
        (held.is_none(), held)
    });

    epics
}

pub(crate) fn keys(list: &Worklist, shown: &[Row<'_>], initiative: Option<&str>) -> Vec<String> {
    gather(list, shown, initiative)
        .into_iter()
        .map(|epic| epic.key)
        .collect()
}

fn layout(
    list: &Worklist,
    epics: &[Epic<'_>],
    edges: &[GraphEdge],
) -> (Vec<(f32, f32)>, Vec<GraphFrame>) {
    let size = (EPIC_NODE_W, EPIC_NODE_H);
    if epics.iter().all(|epic| epic.initiative().is_none()) {
        return (places(edges, epics.len(), size), Vec::new());
    }
    let titles: BTreeMap<String, String> = initiatives(list).into_iter().collect();
    let inset = MARGIN / 2.0;
    let mut spots = Vec::with_capacity(epics.len());
    let mut frames = Vec::new();
    let mut top = inset;
    let mut widest = 0.0_f32;
    for band in epics.chunk_by(|left, right| left.initiative() == right.initiative()) {
        let first = spots.len();
        let within = first..first.saturating_add(band.len());
        let local: Vec<GraphEdge> = edges
            .iter()
            .filter(|edge| within.contains(&edge.from) && within.contains(&edge.to))
            .map(|edge| GraphEdge {
                from: edge.from.saturating_sub(first),
                to: edge.to.saturating_sub(first),
                ..*edge
            })
            .collect();
        let mut bottom = top + FRAME_HEAD;
        for (left, down) in places(&local, band.len(), size) {
            let spot = (left, top + FRAME_HEAD + down - MARGIN);
            widest = widest.max(spot.0 + EPIC_NODE_W);
            bottom = bottom.max(spot.1 + EPIC_NODE_H);
            spots.push(spot);
        }
        let title = band
            .first()
            .and_then(Epic::initiative)
            .and_then(|key| titles.get(key))
            .map_or("No initiative", String::as_str);
        frames.push(GraphFrame {
            title: title.to_owned(),
            left: inset,
            top,
            width: 0.0,
            height: bottom + inset - top,
        });
        top = bottom + inset + GAP_Y;
    }
    for frame in &mut frames {
        frame.width = widest + inset - frame.left;
    }

    (spots, frames)
}

pub(crate) struct View<'a> {
    pub selected: Option<&'a WorkRow>,
    pub needs_you: &'a BTreeSet<String>,
    pub initiative: Option<&'a str>,
    pub now_ms: i64,
}

pub(crate) fn graph(list: &Worklist, shown: &[Row<'_>], view: &View<'_>) -> WorkGraph {
    let epics = gather(list, shown, view.initiative);
    let mut edges = links(list, &epics);
    let (spots, frames) = layout(list, &epics, &edges);
    let chosen = view.selected.and_then(epic_of);
    let at = epics
        .iter()
        .position(|epic| Some(&epic.key) == chosen.as_ref());
    if let Some(at) = at {
        mark_chain(&mut edges, epics.len(), at);
    }
    let nodes: Vec<GraphNode> = epics
        .iter()
        .zip(spots)
        .enumerate()
        .map(|(index, (epic, (left, top)))| {
            let pulls = pulls(epic);
            GraphNode {
                id: epic.id(),
                title: epic.title(),
                state: state(epic, view.needs_you),
                priority: None,
                facts: vec![
                    ("Owners", owners(epic)),
                    ("PRs", pr_summary(&pulls)),
                    ("Reviews", review_summary(&pulls, &list.viewers)),
                    ("Done", finished(epic)),
                    (
                        "Updated",
                        Span::new(updated(epic, view.now_ms), Token::InkMuted),
                    ),
                ],
                progress: None,
                bar: bar(epic, view.needs_you),
                faded: epic.done(),
                selected: at == Some(index),
                focus: false,
                left,
                top,
            }
        })
        .collect();
    let reach = |most: (f32, f32), right: f32, bottom: f32| {
        (most.0.max(right + MARGIN), most.1.max(bottom + MARGIN))
    };
    let (width, height) = nodes.iter().fold((0.0, 0.0), |most, node| {
        reach(most, node.left + EPIC_NODE_W, node.top + EPIC_NODE_H)
    });
    let (width, height) = frames.iter().fold((width, height), |most, frame| {
        reach(most, frame.left + frame.width, frame.top + frame.height)
    });

    WorkGraph {
        nodes,
        edges,
        frames,
        node: (EPIC_NODE_W, EPIC_NODE_H),
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;

    fn task(id: &str, epic: &str, status: &str) -> Value {
        json!({
            "repo": "app", "id": id, "title": id, "url": "", "status": status,
            "labels": [], "blockedBy": [], "updatedAt": "",
            "epic": format!("app#{epic}"), "epicTitle": format!("Epic {epic}"),
        })
    }

    fn drawn(rows: &[Value], needs_you: &[&str], initiative: Option<&str>) -> WorkGraph {
        let list: Worklist = serde_json::from_value(
            json!({"at": 0, "rows": rows, "notes": [], "viewers": ["dana"]}),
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
        let needs_you = needs_you.iter().map(|id| (*id).to_owned()).collect();

        graph(
            &list,
            &shown,
            &View {
                selected: list.rows.first(),
                needs_you: &needs_you,
                initiative,
                now_ms: 0,
            },
        )
    }

    fn facts(node: &GraphNode) -> Vec<&str> {
        node.facts
            .iter()
            .take(4)
            .map(|(_, span)| span.text.as_str())
            .collect()
    }

    #[test]
    fn an_epic_node_sums_its_tasks() {
        let pr = |number: u64, checks: &str, state: &str| {
            json!({
                "number": number, "url": format!("u{number}"), "state": "open", "checks": checks,
                "reviewers": [{"login": "dana", "state": state}], "unresolved": [],
            })
        };
        let mut first = task("1", "9", "done");
        first["owner"] = json!("mei");
        first["pr"] = pr(1, "failure", "approved");
        let mut second = task("2", "9", "todo");
        second["pr"] = pr(2, "success", "reapprove");

        let got = drawn(&[first, second], &["2"], None);
        let node = &got.nodes[0];

        assert_eq!(
            (
                node.id.as_str(),
                node.title.as_str(),
                node.state.text.as_str()
            ),
            ("#9", "Epic 9", "1 needs you")
        );
        assert_eq!(
            facts(node),
            [
                "mei, 1 with no owner",
                "2 open, 1 failing",
                "You, re-approve 1",
                "1 of 2"
            ]
        );
        assert!(node.selected);
        assert_eq!(node.bar, [Token::StatusDone, Token::StatusAttention]);
    }

    #[test]
    fn an_epic_reads_its_head_row_and_admits_missing_tasks() {
        let mut head = task("9", "9", "todo");
        head["level"] = json!("epic");
        head["initiative"] = json!("15");
        let mut child = task("1", "9", "todo");
        child["initiative"] = json!("12");
        let mut alone = head.clone();
        alone["id"] = json!("8");

        let both = drawn(&[child, head], &[], Some("15"));
        let bare = drawn(&[alone], &[], None);

        assert_eq!(both.nodes.len(), 1);
        assert_eq!(bare.nodes[0].facts[3].1.text, "Unknown");
    }

    #[test]
    fn a_blocker_in_another_epic_joins_the_epics() {
        let mut waiting = task("2", "8", "todo");
        waiting["blockedBy"] = json!(["app#1"]);
        let mut inside = task("3", "7", "todo");
        inside["blockedBy"] = json!(["app#1"]);

        let got = drawn(&[task("1", "7", "todo"), waiting, inside], &[], None);

        let kinds: Vec<(&str, &str, EdgeKind)> = got
            .edges
            .iter()
            .map(|edge| {
                (
                    got.nodes[edge.from].id.as_str(),
                    got.nodes[edge.to].id.as_str(),
                    edge.kind,
                )
            })
            .collect();
        assert_eq!(kinds, [("#7", "#8", EdgeKind::Waits)]);
    }

    #[test]
    fn initiatives_frame_their_epics_and_one_can_be_picked() {
        let held = |id: &str, epic: &str, initiative: &str| {
            let mut row = task(id, epic, "todo");
            row["initiative"] = json!(initiative);
            row["initiativeTitle"] = json!(format!("Goal {initiative}"));
            row
        };
        let rows = [
            held("1", "7", "12"),
            held("2", "8", "15"),
            task("3", "9", "todo"),
        ];

        let all = drawn(&rows, &[], None);
        let one = drawn(&rows, &[], Some("15"));

        let titles: Vec<&str> = all
            .frames
            .iter()
            .map(|frame| frame.title.as_str())
            .collect();
        assert_eq!(titles, ["Goal 12", "Goal 15", "No initiative"]);
        assert!(all.frames[1].top > all.frames[0].top + all.frames[0].height);
        let ids: Vec<&str> = one.nodes.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(ids, ["#8"]);
    }
}
