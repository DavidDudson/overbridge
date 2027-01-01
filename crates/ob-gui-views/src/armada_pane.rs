//! The Armada screen: every armada, and the picked one's remaining work, progress and order. It holds the read and the
//! selection; the renderer draws them.

use std::collections::{BTreeMap, BTreeSet};

use ob_gui_api::metrics::graph::{MARGIN, NODE_W, node_height};
use ob_gui_api::{Key, KeyOutcome, Modifiers, Token};
use ob_proto::gui::{
    Armada, ArmadaItem, ArmadaMode, ArmadaStatus, ArmadaSummary, Armadas, Prs, Sidebar, Worklist,
};

use crate::armada_card::Sources;
use crate::armada_panels::ArmadaPanel;
use crate::armada_summary::{self, SummaryView};
use crate::call::{
    ActionCall, armada_focus_call, armada_pause_call, armada_priority_call, armada_retry_call,
};
use crate::fetch::Fetch;
use crate::graph_view::GraphView;
use crate::key::{PrKind, ViewKey, plain};
use crate::lines::Span;
use crate::lists::Goto;
use crate::slot::Slot;
use crate::work_graph::{EdgeKind, GraphEdge, GraphNode, WorkGraph, places};

/// One armada of the list, or one whose file the server could not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmadaEntry {
    pub name: String,
    /// Landed over all, or why there is no count.
    pub count: String,
    /// Paused, done or stalled; none for one running as it should.
    pub word: Option<Span>,
    pub readable: bool,
    pub selected: bool,
    pub standing: ArmadaStanding,
}

/// The sidebar section an armada is listed in, in the order they are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ArmadaStanding {
    NeedsYou,
    Running,
    Paused,
    Unreadable,
    Done,
    Closed,
}

impl ArmadaStanding {
    pub const ALL: [Self; 6] = [
        Self::NeedsYou,
        Self::Running,
        Self::Paused,
        Self::Unreadable,
        Self::Done,
        Self::Closed,
    ];

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::Unreadable => "Unreadable",
            Self::Done => "Done",
            Self::Closed => "Closed",
        }
    }

    const fn opens_first(self) -> bool {
        !matches!(self, Self::Done | Self::Closed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmadaSection {
    pub standing: ArmadaStanding,
    pub open: bool,
    /// Filled even when the section is folded.
    pub cards: Vec<ArmadaEntry>,
}

fn standing(armada: &Armada) -> ArmadaStanding {
    if finished(armada) {
        ArmadaStanding::Done
    } else if count(armada, needs_you) > 0 {
        ArmadaStanding::NeedsYou
    } else if armada.paused {
        ArmadaStanding::Paused
    } else {
        ArmadaStanding::Running
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmadaRow {
    /// Its node's place in the graph, which leaves out hidden items.
    pub index: usize,
    pub key: String,
    pub number: String,
    pub title: String,
    pub state: Span,
    /// Why it is where it is, or what it waits on.
    pub why: String,
    pub workspace: Option<String>,
    /// It needs no workspace any more.
    pub landed: bool,
    pub pr: Option<(String, Option<String>)>,
    pub retry: bool,
    /// The item the armada finishes first.
    pub focus: bool,
}

impl ArmadaRow {
    /// It can be made the focus.
    #[must_use]
    pub const fn focusable(&self) -> bool {
        !self.focus && !self.landed
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmadaDetail {
    pub name: String,
    /// How far ahead its work goes, 1 first.
    pub priority: u32,
    /// `Running · pr mode`.
    pub state: String,
    pub paused: bool,
    pub finished: bool,
    pub stats: Vec<Span>,
    /// What has not landed, then what has while done items show; a finished armada lists
    /// everything. A row's index is its node's in the graph.
    pub rows: Vec<ArmadaRow>,
    /// The landed items the user can show or hide; none in a finished armada.
    pub done: usize,
    /// One of its items is the focus, so it can be cleared.
    pub focused: bool,
}

pub(crate) const fn landed(item: &ArmadaItem) -> bool {
    matches!(item.status, ArmadaStatus::Merged | ArmadaStatus::Dropped)
}

fn finished(armada: &Armada) -> bool {
    !armada.items.is_empty() && armada.items.iter().all(landed)
}

/// Waiting on the user: its agent asks, or the item stalled.
const fn needs_you(item: &ArmadaItem) -> bool {
    matches!(item.status, ArmadaStatus::Stalled)
        || matches!(item.status, ArmadaStatus::Running) && item.waiting && !item.held
}

pub(crate) fn number_of(id: &str) -> String {
    let id = plain(id);
    if id.chars().all(|letter| letter.is_ascii_digit()) {
        format!("#{id}")
    } else {
        id
    }
}

/// The numbers of what it waits on that has not landed.
fn waits(item: &ArmadaItem, by_key: &BTreeMap<&str, &ArmadaItem>) -> Vec<String> {
    item.after
        .iter()
        .filter_map(|key| by_key.get(key.as_str()))
        .filter(|blocker| !landed(blocker))
        .map(|blocker| number_of(&blocker.id))
        .collect()
}

pub(crate) fn status_span(status: ArmadaStatus) -> Span {
    let (word, token) = match status {
        ArmadaStatus::Merged => ("Merged", Token::StageMerged),
        ArmadaStatus::Dropped => ("Dropped", Token::InkMuted),
        ArmadaStatus::Stalled => ("Stalled", Token::StatusFailed),
        ArmadaStatus::PrOpen => ("PR open", Token::StageMergeable),
        ArmadaStatus::Running => ("Running", Token::StatusRunning),
        ArmadaStatus::Pending => ("Waiting", Token::InkMuted),
        ArmadaStatus::Unknown => ("Unknown", Token::InkMuted),
    };

    Span::new(word, token)
}

pub(crate) fn state(item: &ArmadaItem) -> Span {
    match item.status {
        status @ (ArmadaStatus::Merged | ArmadaStatus::Dropped | ArmadaStatus::Stalled) => {
            status_span(status)
        }
        _ if item.held => Span::new("Blocked", Token::StatusAttention),
        ArmadaStatus::Running if item.waiting => Span::new("Needs you", Token::StatusAttention),
        status @ (ArmadaStatus::PrOpen
        | ArmadaStatus::Running
        | ArmadaStatus::Pending
        | ArmadaStatus::Unknown) => status_span(status),
    }
}

fn why(item: &ArmadaItem, waits: &[String]) -> String {
    if let Some(reason) = item.reason.as_deref().filter(|_| !landed(item)) {
        return plain(&reason.replace('\n', " "));
    }

    if matches!(item.status, ArmadaStatus::Dropped) && item.pr.is_none() {
        return "Closed with no PR".to_owned();
    }
    if matches!(item.status, ArmadaStatus::PrOpen) {
        return "Awaiting review".to_owned();
    }
    if matches!(item.status, ArmadaStatus::Running) && item.waiting && !item.held {
        return "Its agent is asking".to_owned();
    }
    if landed(item) || waits.is_empty() {
        return String::new();
    }

    format!("Waits on {}", waits.join(", "))
}

fn is_focus(armada: &Armada, item: &ArmadaItem) -> bool {
    !landed(item) && armada.focus.as_deref() == Some(item.key.as_str())
}

fn row(
    armada: &Armada,
    index: usize,
    item: &ArmadaItem,
    by_key: &BTreeMap<&str, &ArmadaItem>,
) -> ArmadaRow {
    let focus = is_focus(armada, item);

    ArmadaRow {
        index,
        key: item.key.clone(),
        number: number_of(&item.id),
        title: plain(&item.title),
        state: state(item),
        why: why(item, &waits(item, by_key)),
        workspace: item.workspace.clone().filter(|_| !landed(item)),
        landed: landed(item),
        pr: item.pr.map(|pr| (format!("#{pr}"), item.pr_url.clone())),
        retry: item.status == ArmadaStatus::Stalled,
        focus,
    }
}

fn by_key(armada: &Armada) -> BTreeMap<&str, &ArmadaItem> {
    armada
        .items
        .iter()
        .map(|item| (item.key.as_str(), item))
        .collect()
}

fn count(armada: &Armada, wanted: impl Fn(&ArmadaItem) -> bool) -> usize {
    armada.items.iter().filter(|item| wanted(item)).count()
}

fn stats(armada: &Armada) -> Vec<Span> {
    let status = |status| count(armada, |item| item.status == status);
    let merged = count(armada, landed);
    let stalled = status(ArmadaStatus::Stalled);

    vec![
        Span::new(
            format!("{merged} of {} landed", armada.items.len()),
            Token::InkBright,
        ),
        Span::new(
            format!("{} PR open", status(ArmadaStatus::PrOpen)),
            Token::Ink,
        ),
        Span::new(
            format!("{} running", status(ArmadaStatus::Running)),
            Token::Ink,
        ),
        Span::new(
            format!("{stalled} stalled"),
            if stalled > 0 {
                Token::StatusFailed
            } else {
                Token::Ink
            },
        ),
        Span::new(
            format!("{} pending", status(ArmadaStatus::Pending)),
            Token::Ink,
        ),
    ]
}

fn word(armada: &Armada) -> Option<Span> {
    let stalled = count(armada, |item| item.status == ArmadaStatus::Stalled);

    if finished(armada) {
        Some(Span::new("done", Token::InkMuted))
    } else if armada.paused {
        Some(Span::new("paused", Token::InkMuted))
    } else {
        (stalled > 0).then(|| Span::new(format!("{stalled} stalled"), Token::StatusFailed))
    }
}

fn heading(armada: &Armada) -> String {
    let mode = match armada.mode {
        ArmadaMode::Pr => " · pr mode",
        ArmadaMode::Merge => " · merge mode",
        ArmadaMode::Unknown => "",
    };
    let state = if finished(armada) {
        "Finished"
    } else if armada.paused {
        "Paused"
    } else {
        "Running"
    };

    format!("{state}{mode}")
}

pub const HIGHEST_PRIORITY: u32 = 1;
pub const LOWEST_PRIORITY: u32 = 99;

fn priority_of(armada: &Armada) -> u32 {
    armada.priority.unwrap_or(2)
}

/// A line between columns runs behind any card standing between them, in the rows it spans.
fn covered(places: &[(f32, f32)], from: usize, to: usize) -> bool {
    let (Some(&(start, row)), Some(&(end, level))) = (places.get(from), places.get(to)) else {
        return false;
    };
    let rows = row.min(level)..=row.max(level);

    places
        .iter()
        .any(|&(left, top)| start < left && left < end && rows.contains(&top))
}

/// The unlanded blockers no line shows: one a card covers, or one the armada does not list.
fn undrawn(
    item: &ArmadaItem,
    to: usize,
    at: &BTreeMap<&str, usize>,
    by_key: &BTreeMap<&str, &ArmadaItem>,
    places: &[(f32, f32)],
) -> Vec<String> {
    item.after
        .iter()
        .filter(|_| !landed(item))
        // a hidden blocker has landed, so it is not one the card waits on
        .filter_map(|key| {
            by_key.get(key.as_str()).map_or_else(
                || Some(plain(key)),
                |blocker| {
                    at.get(key.as_str())
                        .filter(|&&from| !landed(blocker) && covered(places, from, to))
                        .map(|_| number_of(&blocker.id))
                },
            )
        })
        .collect()
}

/// Left to right in the order items can land; an edge is marked once its blocker has.
fn graph(armada: &Armada, items: &[&ArmadaItem], sources: &Sources<'_>) -> WorkGraph {
    let at: BTreeMap<&str, usize> = items
        .iter()
        .enumerate()
        .map(|(index, item)| (item.key.as_str(), index))
        .collect();
    let by_key = by_key(armada);
    let mut seen = BTreeSet::new();
    let edges: Vec<GraphEdge> = items
        .iter()
        .enumerate()
        .flat_map(|(to, item)| item.after.iter().map(move |key| (to, key)))
        .filter_map(|(to, key)| {
            let &from = at.get(key.as_str())?;
            let done = by_key.get(key.as_str()).is_some_and(|item| landed(item));

            (from != to).then_some(GraphEdge {
                from,
                to,
                kind: if done {
                    EdgeKind::Finished
                } else {
                    EdgeKind::Waits
                },
                on_chain: false,
            })
        })
        .filter(|edge| seen.insert((edge.from, edge.to)))
        .collect();
    // which column and row a node takes does not depend on how tall the cards are
    let grid = places(&edges, items.len(), (NODE_W, node_height(0)));
    let cards: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let workspace = item.workspace.as_deref().filter(|_| !landed(item));
            let undrawn = undrawn(item, index, &at, &by_key, &grid);

            sources.facts(item, workspace, &undrawn)
        })
        .collect();
    // the tallest card sets every node's height
    let rows = cards.iter().map(Vec::len).max().unwrap_or_default();
    let size = (NODE_W, node_height(rows));
    let nodes: Vec<GraphNode> = items
        .iter()
        .zip(places(&edges, items.len(), size))
        .zip(cards)
        .map(|((item, (left, top)), facts)| GraphNode {
            id: number_of(&item.id),
            title: plain(&item.title),
            state: state(item),
            priority: sources.priority(item, priority_of(armada)),
            facts,
            progress: None,
            bar: Vec::new(),
            faded: landed(item),
            selected: false,
            focus: is_focus(armada, item),
            left,
            top,
        })
        .collect();
    let far = |along: fn(&GraphNode) -> f32, extent: f32| {
        nodes.iter().map(along).fold(0.0_f32, f32::max) + extent + MARGIN
    };

    WorkGraph {
        width: far(|node| node.left, size.0),
        height: far(|node| node.top, size.1),
        nodes,
        edges,
        frames: Vec::new(),
        node: size,
    }
}

#[derive(Debug, Default)]
pub struct ArmadaPane {
    view: Slot<Armadas>,
    /// The views the cards are joined from.
    sidebar: Slot<Sidebar>,
    prs: Slot<Prs>,
    work: Slot<Worklist>,
    selected: Option<String>,
    show_done: bool,
    graph_view: GraphView,
    panel: ArmadaPanel,
    /// The sections folded or unfolded from how they open at start.
    toggled: BTreeSet<ArmadaStanding>,
    /// Another panel was picked and is not yet saved.
    unsaved_panel: bool,
    call: Option<ActionCall>,
    open: Option<Goto>,
    refused: Option<String>,
    summary: Slot<ArmadaSummary>,
    /// The user asked for an open armada's summary; a closed one shows it regardless.
    summarised: bool,
}

impl ArmadaPane {
    /// Returns whether to redraw.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        let before = self.shown_keys();
        let standing = self.selected_standing();
        let changed = self.view.refresh(fetch, &ViewKey::Armadas);
        let listed = self.is_listed();
        // before the first read there is nothing to choose from, so a pick made early stands
        if changed && self.view.model().is_some() && !listed {
            let first = self.armadas().find(|armada| !finished(armada));
            let first = first.or_else(|| self.armadas().next());
            let name = first.map(|armada| armada.name.clone());
            let name = name.or_else(|| self.names().next().map(str::to_owned));
            self.pick(name);
        }
        if changed && self.selected_standing() != standing {
            self.reveal_selected();
        }
        // the old pan and zoom would frame a graph whose nodes came or went
        if changed && before != self.shown_keys() {
            self.graph_view.ask_fit();
        }

        changed
    }

    fn shown_keys(&self) -> Option<Vec<String>> {
        let armada = self.picked()?;

        Some(self.shown(armada).map(|item| item.key.clone()).collect())
    }

    /// Takes a read of a view the cards are joined from. Returns whether a card changed.
    pub fn refresh_source(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool {
        let before = self.graph();
        if *key == ViewKey::Sidebar {
            self.sidebar.refresh(fetch, key);
        } else if *key == ViewKey::Prs(PrKind::Prs) {
            self.prs.refresh(fetch, key);
        } else if *key == ViewKey::Worklist {
            self.work.refresh(fetch, key);
        }

        before != self.graph()
    }

    fn armadas(&self) -> impl Iterator<Item = &Armada> {
        self.view.model().into_iter().flat_map(|view| &view.armadas)
    }

    fn picked(&self) -> Option<&Armada> {
        let selected = self.selected.as_deref()?;

        self.armadas().find(|armada| armada.name == selected)
    }

    /// The open armadas, then the closed ones.
    fn names(&self) -> impl Iterator<Item = &str> {
        let closed = self.view.model().into_iter().flat_map(|view| &view.closed);

        self.armadas()
            .map(|armada| armada.name.as_str())
            .chain(closed.map(|armada| armada.name.as_str()))
    }

    fn is_listed(&self) -> bool {
        let selected = self.selected.as_deref();

        self.names().any(|name| Some(name) == selected)
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.is_listed() && self.picked().is_none()
    }

    pub const fn toggle_summary(&mut self) {
        self.summarised = !self.summarised;
    }

    #[must_use]
    pub fn shows_summary(&self) -> bool {
        self.summarised || self.is_closed()
    }

    /// The read the shown summary comes from.
    #[must_use]
    pub fn summary_key(&self) -> Option<ViewKey> {
        self.selected
            .clone()
            .filter(|_| self.shows_summary())
            .map(ViewKey::ArmadaSummary)
    }

    /// The summary read a newly shown armada still owes.
    #[must_use]
    pub fn unread_summary(&self) -> Option<ViewKey> {
        let unread = self.summary.model().is_none() && self.summary.error().is_none();

        self.summary_key().filter(|_| unread)
    }

    /// Returns whether to redraw. A summary of an armada no longer picked is dropped.
    pub fn refresh_summary(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool {
        self.summary_key().as_ref() == Some(key) && self.summary.refresh(fetch, key)
    }

    /// The picked armada's summary, once read.
    #[must_use]
    pub fn summary(&self) -> Option<SummaryView> {
        self.summary.model().map(armada_summary::view)
    }

    /// Opens the ticket's workspace or, once removed, its finished record. With neither, its PR.
    pub fn open_row(&mut self, index: usize) {
        let row = self.summary.model().and_then(|view| view.rows.get(index));
        let goto = row.and_then(
            |row| match (row.workspace.clone(), row.removed, row.recorded) {
                (Some(ws), false, _) => Some(Goto::Workspace(ws)),
                (Some(ws), true, true) => Some(Goto::Finished(ws)),
                _ => row.prs.iter().find_map(|pr| pr.url.clone()).map(Goto::Url),
            },
        );
        self.open = goto;
    }

    fn pick(&mut self, name: Option<String>) {
        if self.selected != name {
            self.selected = name;
            self.summary = Slot::new();
            self.summarised = false;
            self.show_done = false;
            self.graph_view = GraphView::default();
        }
    }

    /// Picks an armada and unfolds the section it is in.
    pub fn select(&mut self, name: &str) {
        self.pick(Some(name.to_owned()));
        self.reveal_selected();
    }

    fn is_open(&self, standing: ArmadaStanding) -> bool {
        standing.opens_first() != self.toggled.contains(&standing)
    }

    pub fn toggle_section(&mut self, standing: ArmadaStanding) {
        if !self.toggled.remove(&standing) {
            self.toggled.insert(standing);
        }
    }

    fn selected_standing(&self) -> Option<ArmadaStanding> {
        self.entries()?
            .into_iter()
            .find(|entry| entry.selected)
            .map(|entry| entry.standing)
    }

    fn reveal_selected(&mut self) {
        let folded = self
            .selected_standing()
            .filter(|&standing| !self.is_open(standing));
        if let Some(standing) = folded {
            self.toggle_section(standing);
        }
    }

    /// The sidebar's sections, empty ones left out. None until the first read.
    #[must_use]
    pub fn sections(&self) -> Option<Vec<ArmadaSection>> {
        let entries = self.entries()?;
        let sections = ArmadaStanding::ALL.into_iter().filter_map(|standing| {
            let cards: Vec<ArmadaEntry> = entries
                .iter()
                .filter(|entry| entry.standing == standing)
                .cloned()
                .collect();

            (!cards.is_empty()).then(|| ArmadaSection {
                standing,
                open: self.is_open(standing),
                cards,
            })
        });

        Some(sections.collect())
    }

    #[must_use]
    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// Items across every armada that wait on the user.
    #[must_use]
    pub fn needs_you(&self) -> usize {
        self.armadas().map(|armada| count(armada, needs_you)).sum()
    }

    /// None until the first read.
    fn entries(&self) -> Option<Vec<ArmadaEntry>> {
        let view = self.view.model()?;
        let readable = view.armadas.iter().map(|armada| ArmadaEntry {
            name: armada.name.clone(),
            count: format!("{}/{}", count(armada, landed), armada.items.len()),
            word: word(armada),
            readable: true,
            selected: self.selected.as_deref() == Some(armada.name.as_str()),
            standing: standing(armada),
        });
        let broken = view.unreadable.iter().map(|broken| ArmadaEntry {
            name: plain(&broken.name),
            count: "Can't read its file".to_owned(),
            word: None,
            readable: false,
            selected: false,
            standing: ArmadaStanding::Unreadable,
        });

        let closed = view.closed.iter().map(|armada| ArmadaEntry {
            name: armada.name.clone(),
            count: format!("{} tickets", armada.total),
            word: Some(Span::new("closed", Token::InkMuted)),
            readable: true,
            selected: self.selected.as_deref() == Some(armada.name.as_str()),
            standing: ArmadaStanding::Closed,
        });

        Some(readable.chain(closed).chain(broken).collect())
    }

    #[must_use]
    pub fn detail(&self) -> Option<ArmadaDetail> {
        let armada = self.picked()?;
        let by_key = by_key(armada);
        let all_landed = finished(armada);
        let mut rows: Vec<ArmadaRow> = self
            .shown(armada)
            .enumerate()
            .map(|(index, item)| row(armada, index, item, &by_key))
            .collect();
        if !all_landed {
            rows.sort_by_key(|row| row.landed);
        }

        Some(ArmadaDetail {
            priority: priority_of(armada),
            name: armada.name.clone(),
            state: heading(armada),
            paused: armada.paused,
            finished: all_landed,
            stats: stats(armada),
            rows,
            done: if all_landed { 0 } else { count(armada, landed) },
            focused: armada.items.iter().any(|item| is_focus(armada, item)),
        })
    }

    /// The items the list and the graph draw: what landed only when asked, or when all of it has.
    fn shown<'a>(&self, armada: &'a Armada) -> impl Iterator<Item = &'a ArmadaItem> {
        let all = self.show_done || finished(armada);

        armada.items.iter().filter(move |item| all || !landed(item))
    }

    /// Shows or hides the landed items. The graph changes shape, so it is framed afresh.
    pub fn toggle_done(&mut self) {
        self.show_done = !self.show_done;
        self.graph_view = GraphView::default();
    }

    #[must_use]
    pub const fn shows_done(&self) -> bool {
        self.show_done
    }

    #[must_use]
    pub fn graph(&self) -> Option<WorkGraph> {
        let armada = self.picked()?;
        let sources = Sources::new(self.sidebar.model(), self.prs.model(), self.work.model());
        let items: Vec<&ArmadaItem> = self.shown(armada).collect();

        Some(graph(armada, &items, &sources))
    }

    #[must_use]
    pub const fn panel(&self) -> ArmadaPanel {
        self.panel
    }

    /// Opens on the panel a window kept.
    pub const fn restore_panel(&mut self, panel: ArmadaPanel) {
        self.panel = panel;
    }

    pub fn show_panel(&mut self, panel: ArmadaPanel) {
        self.unsaved_panel |= panel != self.panel;
        self.panel = panel;
    }

    /// Whether a pick has yet to be saved, which the caller then does.
    pub const fn take_unsaved_panel(&mut self) -> bool {
        std::mem::replace(&mut self.unsaved_panel, false)
    }

    #[must_use]
    pub const fn graph_view(&self) -> &GraphView {
        &self.graph_view
    }

    pub const fn graph_view_mut(&mut self) -> &mut GraphView {
        &mut self.graph_view
    }

    /// Opens the item's workspace while it has one, else its PR.
    pub fn open_item(&mut self, index: usize) {
        let Some(item) = self
            .picked()
            .and_then(|armada| self.shown(armada).nth(index))
        else {
            return;
        };

        let workspace = item.workspace.clone().filter(|_| !landed(item));
        self.open = match (workspace, item.pr_url.clone()) {
            (Some(ws), Some(url)) => Some(Goto::WorkspaceOr(ws, url)),
            (ws, url) => ws.map(Goto::Workspace).or_else(|| url.map(Goto::Url)),
        };
    }

    pub fn open(&mut self, goto: Goto) {
        self.open = Some(goto);
    }

    pub const fn take_open(&mut self) -> Option<Goto> {
        self.open.take()
    }

    /// Moves an unfinished armada `by` steps down the order; 1 is first.
    pub fn reprioritise(&mut self, by: i32) {
        self.call = self
            .picked()
            .filter(|armada| !finished(armada))
            .and_then(|armada| {
                let now = priority_of(armada);
                let next = now
                    .saturating_add_signed(by)
                    .clamp(HIGHEST_PRIORITY, LOWEST_PRIORITY);

                (next != now).then(|| armada_priority_call(&armada.name, next))
            });
    }

    /// Pauses a running armada, resumes a paused one.
    pub fn toggle_pause(&mut self) {
        self.call = self
            .picked()
            .filter(|armada| !finished(armada))
            .map(|armada| armada_pause_call(&armada.name, !armada.paused));
    }

    pub fn retry(&mut self, key: &str) {
        self.call = self
            .picked()
            .filter(|armada| {
                armada
                    .items
                    .iter()
                    .any(|item| item.key == key && item.status == ArmadaStatus::Stalled)
            })
            .map(|armada| armada_retry_call(&armada.name, key));
    }

    pub fn focus(&mut self, key: &str) {
        self.call = self
            .picked()
            .filter(|armada| {
                armada
                    .items
                    .iter()
                    .any(|item| item.key == key && !landed(item))
            })
            .map(|armada| armada_focus_call(&armada.name, Some(key)));
    }

    pub fn clear_focus(&mut self) {
        self.call = self
            .picked()
            .filter(|armada| armada.focus.is_some())
            .map(|armada| armada_focus_call(&armada.name, None));
    }

    pub const fn take_call(&mut self) -> Option<ActionCall> {
        self.call.take()
    }

    /// A refusal stands until the next action answers.
    pub fn posted(&mut self, result: Result<(), String>) {
        self.refused = result.err().map(|why| plain(&why));
    }

    /// Up and down pick an armada and stop at the ends.
    pub fn key(&mut self, key: &Key) -> KeyOutcome {
        if key.modifiers != Modifiers::NONE {
            return KeyOutcome::Ignored;
        }
        let delta = match key.name.as_str() {
            "j" | "down" => 1,
            "k" | "up" => -1,
            "s" if !self.is_closed() => {
                self.toggle_summary();
                return KeyOutcome::Consumed;
            }
            "v" if !self.shows_summary() => {
                self.show_panel(self.panel.other());
                return KeyOutcome::Consumed;
            }
            _other => return KeyOutcome::Ignored,
        };
        let names: Vec<String> = self
            .sections()
            .into_iter()
            .flatten()
            .flat_map(|section| section.cards)
            .filter(|card| card.readable)
            .map(|card| card.name)
            .collect();
        let at = names
            .iter()
            .position(|name| Some(name) == self.selected.as_ref());
        let next = at
            .map(|at| crate::lines::step(at, delta, names.len()))
            .and_then(|to| names.get(to));
        if let Some(next) = next {
            self.select(next);
        }

        KeyOutcome::Consumed
    }

    pub fn errors(&self) -> impl Iterator<Item = &str> {
        let broken = self
            .view
            .model()
            .into_iter()
            .flat_map(|view| &view.unreadable)
            .map(|broken| broken.error.as_str());

        self.view
            .error()
            .into_iter()
            .chain(self.summary.error().filter(|_| self.shows_summary()))
            .chain(self.refused.as_deref())
            .chain(broken)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;
    use crate::fetch::FetchError;

    struct Body(String);

    impl Fetch for Body {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.clone())
        }
    }

    struct Down;

    impl Fetch for Down {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Err(FetchError::Unavailable("down".to_owned()))
        }
    }

    fn item(id: u32, status: &str, after: &[u32]) -> serde_json::Value {
        let after: Vec<String> = after.iter().map(|id| format!("app#{id}")).collect();

        json!({"key": format!("app#{id}"), "repo": "app", "id": id.to_string(), "title": "t",
            "status": status, "after": after, "workspace": format!("ws{id}"), "pr": id.saturating_add(100),
            "prUrl": format!("https://github.com/acme/app/pull/{}", id.saturating_add(100))})
    }

    fn pane() -> ArmadaPane {
        let mut waiting = item(3, "running", &[1]);
        waiting["waiting"] = json!(true);
        let view = json!({"armadas": [
            {"name": "done", "mode": "pr", "paused": false, "items": [item(9, "merged", &[])]},
            {"name": "night", "mode": "pr", "paused": false, "items": [
                item(1, "merged", &[]), item(2, "stalled", &[1]), waiting,
                item(4, "pending", &[1, 2, 3]),
            ]},
        ], "unreadable": [{"name": "infra", "error": "bad json"}]});
        let mut pane = ArmadaPane::default();
        pane.refresh(&Body(view.to_string()));
        pane
    }

    #[test]
    fn the_first_unfinished_armada_opens_with_its_remaining_work_and_why() {
        let pane = pane();
        let detail = pane.detail().expect("picked");
        let rows: Vec<_> = detail
            .rows
            .iter()
            .map(|row| {
                (
                    row.number.as_str(),
                    row.state.text.as_str(),
                    row.why.as_str(),
                    row.retry,
                )
            })
            .collect();

        assert_eq!((detail.name.as_str(), detail.done), ("night", 1));
        assert_eq!(
            rows,
            [
                ("#2", "Stalled", "", true),
                ("#3", "Needs you", "Its agent is asking", false),
                ("#4", "Waiting", "Waits on #2, #3", false),
            ]
        );
        assert_eq!(pane.needs_you(), 2);
        let counts: Vec<_> = pane
            .entries()
            .expect("read")
            .into_iter()
            .map(|entry| (entry.name, entry.count))
            .collect();
        assert_eq!(
            counts,
            [
                ("done".to_owned(), "1/1".to_owned()),
                ("night".to_owned(), "1/4".to_owned()),
                ("infra".to_owned(), "Can't read its file".to_owned()),
            ]
        );
    }

    #[test]
    fn armadas_are_sectioned_by_standing_and_picking_one_unfolds_its_section() {
        let mut pane = pane();
        let shown = |pane: &ArmadaPane| -> Vec<(ArmadaStanding, bool, Vec<String>)> {
            pane.sections()
                .expect("read")
                .into_iter()
                .map(|section| {
                    let names = section.cards.into_iter().map(|card| card.name).collect();
                    (section.standing, section.open, names)
                })
                .collect()
        };
        let section = |standing, open, name: &str| (standing, open, vec![name.to_owned()]);

        assert_eq!(
            shown(&pane),
            [
                section(ArmadaStanding::NeedsYou, true, "night"),
                section(ArmadaStanding::Unreadable, true, "infra"),
                section(ArmadaStanding::Done, false, "done"),
            ]
        );
        pane.toggle_section(ArmadaStanding::NeedsYou);
        pane.select("done");
        assert_eq!(
            shown(&pane),
            [
                section(ArmadaStanding::NeedsYou, false, "night"),
                section(ArmadaStanding::Unreadable, true, "infra"),
                section(ArmadaStanding::Done, true, "done"),
            ]
        );
        pane.toggle_section(ArmadaStanding::NeedsYou);
        pane.toggle_section(ArmadaStanding::Done);
        pane.select("night");
        let _outcome = pane.key(&Key {
            name: "j".to_owned(),
            modifiers: Modifiers::NONE,
        });
        assert_eq!(
            (pane.selected.as_deref(), shown(&pane)[2].1),
            (Some("done"), true)
        );
    }

    #[test]
    fn a_read_that_folds_the_picked_armada_away_unfolds_its_new_section() {
        let mut pane = ArmadaPane::default();
        let read = |status: &str| {
            Body(
                serde_json::json!({"armadas": [{"name": "night", "mode": "pr",
                    "paused": false, "items": [{"key": "app#1", "repo": "app", "id": "1",
                        "title": "t", "status": status, "workspace": "one"}]}]})
                .to_string(),
            )
        };
        pane.refresh(&read("running"));
        pane.refresh(&read("merged"));

        let open: Vec<_> = pane
            .sections()
            .expect("read")
            .into_iter()
            .map(|section| (section.standing, section.open))
            .collect();
        assert_eq!(open, [(ArmadaStanding::Done, true)]);
    }

    #[test]
    fn the_graph_marks_edges_whose_blocker_landed_and_orders_left_to_right() {
        let mut pane = pane();
        pane.toggle_done();
        let graph = pane.graph().expect("picked");
        let kinds: Vec<_> = graph
            .edges
            .iter()
            .map(|edge| (edge.from, edge.to, edge.kind))
            .collect();

        assert_eq!(
            kinds,
            [
                (0, 1, EdgeKind::Finished),
                (0, 2, EdgeKind::Finished),
                (0, 3, EdgeKind::Finished),
                (1, 3, EdgeKind::Waits),
                (2, 3, EdgeKind::Waits),
            ]
        );
        assert!(graph.nodes[0].left < graph.nodes[1].left);
        assert!(graph.nodes[1].left < graph.nodes[3].left);
        assert_eq!(graph.nodes[3].state.text, "Waiting");
        assert_eq!(
            facts(&graph.nodes[3]),
            [("Repo", "app"), ("Workspace", "ws4"), ("PR", "#104")]
        );
    }

    #[test]
    fn done_items_stay_out_of_the_graph_and_the_list_until_asked_for() {
        let mut pane = pane();
        let drawn = |pane: &ArmadaPane| {
            let graph = pane.graph().expect("picked");
            let nodes: Vec<String> = graph.nodes.iter().map(|node| node.id.clone()).collect();
            let edges: Vec<(usize, usize)> = graph
                .edges
                .iter()
                .map(|edge| (edge.from, edge.to))
                .collect();
            let also: Vec<_> = graph
                .nodes
                .iter()
                .flat_map(facts)
                .filter(|fact| fact.0 == "Also after")
                .map(|fact| fact.1.to_owned())
                .collect();
            let rows: Vec<(usize, String)> = pane
                .detail()
                .expect("picked")
                .rows
                .into_iter()
                .map(|row| (row.index, row.number))
                .collect();

            (nodes, edges, also, rows)
        };
        let rows = |rows: &[(usize, &str)]| -> Vec<(usize, String)> {
            rows.iter()
                .map(|&(index, number)| (index, number.to_owned()))
                .collect()
        };

        let hidden = drawn(&pane);
        pane.toggle_done();
        let shown = drawn(&pane);

        assert_eq!(hidden.0, ["#2", "#3", "#4"]);
        assert_eq!(hidden.1, [(0, 2), (1, 2)]);
        assert_eq!(hidden.2, Vec::<String>::new());
        assert_eq!(hidden.3, rows(&[(0, "#2"), (1, "#3"), (2, "#4")]));
        assert_eq!(shown.0, ["#1", "#2", "#3", "#4"]);
        assert_eq!(shown.3, rows(&[(1, "#2"), (2, "#3"), (3, "#4"), (0, "#1")]));
    }

    #[test]
    fn a_read_that_changes_the_drawn_items_frames_the_graph_afresh() {
        let view = |status| {
            let view = json!({"armadas": [{"name": "night", "mode": "pr", "paused": false,
                "items": [item(1, status, &[]), item(2, "pending", &[1])]}]});
            Body(view.to_string())
        };
        let framed = |pane: &mut ArmadaPane| {
            pane.graph_view_mut()
                .settle((100.0, 100.0), (50.0, 50.0), None);
            pane.graph_view().pan()
        };
        let mut pane = ArmadaPane::default();
        pane.refresh(&view("running"));
        let fitted = framed(&mut pane);
        pane.graph_view_mut().move_by(7.0, 3.0);
        let panned = framed(&mut pane);

        pane.refresh(&view("pr-open"));
        let same_items = framed(&mut pane);
        pane.refresh(&view("merged"));
        let one_gone = framed(&mut pane);

        assert_eq!((same_items, one_gone), (panned, fitted));
        assert_ne!(panned, fitted);
    }

    #[test]
    fn a_card_names_only_the_blockers_no_line_shows() {
        let same_row = vec![
            item(1, "pending", &[]),
            item(2, "pending", &[1]),
            item(3, "pending", &[1, 2, 99]),
        ];
        let across_rows = vec![
            item(1, "pending", &[]),
            item(2, "pending", &[1]),
            item(3, "pending", &[1]),
            item(4, "pending", &[2]),
            item(5, "pending", &[1, 3]),
        ];
        let named = |items| {
            let view = json!({"armadas": [{"name": "night", "mode": "pr", "paused": false,
                "items": items}], "bad": []});
            let mut pane = ArmadaPane::default();
            pane.refresh(&Body(view.to_string()));
            pane.graph()
                .expect("picked")
                .nodes
                .iter()
                .map(|node| {
                    facts(node)
                        .into_iter()
                        .find(|fact| fact.0 == "Also after")
                        .map(|fact| fact.1.to_owned())
                })
                .collect::<Vec<_>>()
        };

        assert_eq!(named(same_row), [None, None, Some("#1, app#99".to_owned())]);
        assert_eq!(
            named(across_rows),
            [None, None, None, None, Some("#1".to_owned())]
        );
    }

    fn facts(node: &GraphNode) -> Vec<(&str, &str)> {
        node.facts
            .iter()
            .map(|(label, value)| (*label, value.text.as_str()))
            .collect()
    }

    #[test]
    fn a_card_joins_the_other_views_and_leaves_out_what_none_has() {
        let mut pane = pane();
        let sidebar = json!({"workspaces": [{"ws": "ws3", "agent": {"state": "waiting"}, "repos": [],
            "iceboxed": false, "blocked": false, "state": {"chips": [], "pending": [],
                "headline": {"key": "pending.plan", "class": "pending", "glyph": "g", "color": "c", "text": "plan approval"},
                "progress": {"cells": [], "current": "ci", "mergeable": false, "closed": false, "text": "ci", "bar": [],
                    "steps": {"headline": "6 of 11 · ci", "done": 6, "total": 11, "list": []}}}}]});
        let prs = json!({"kind": "prs", "at": 0, "rows": [{"repo": "acme/app", "number": 103, "title": "t",
            "url": "https://github.com/acme/app/pull/103",
            "author": "a", "draft": false, "updatedAt": "", "ci": "failure", "decision": "APPROVED"}]});
        let list = json!({"at": 0, "notes": [], "rows": [{"repo": "app", "id": "3", "title": "t", "url": "",
            "status": "todo", "labels": [], "blockedBy": [], "updatedAt": "", "priority": 1,
            "place": 1}]});
        for (key, body) in [
            (ViewKey::Sidebar, sidebar),
            (ViewKey::Prs(PrKind::Prs), prs),
            (ViewKey::Worklist, list),
        ] {
            assert!(
                pane.refresh_source(&Body(body.to_string()), &key),
                "{key:?}"
            );
        }

        pane.toggle_done();
        let graph = pane.graph().expect("picked");

        assert_eq!(
            facts(&graph.nodes[2]),
            [
                ("Repo", "app"),
                ("Workspace", "ws3"),
                ("Agent", "plan approval"),
                ("Steps", "6 of 11 · ci"),
                ("PR", "#103"),
                ("CI", "Failing"),
                ("Review", "Approved"),
                ("Merge", "Checks failing"),
            ]
        );
        let priorities: Vec<_> = graph
            .nodes
            .iter()
            .map(|node| node.priority.as_ref().map(|span| span.text.as_str()))
            .collect();
        assert_eq!(priorities, [None, None, Some("2.1"), None]);
        assert_eq!(facts(&graph.nodes[0]), [("Repo", "app"), ("PR", "#101")]);
    }

    #[test]
    fn an_item_opens_its_workspace_and_a_landed_one_its_pr() {
        let mut pane = pane();

        // the first node is #2 while #1 is hidden
        pane.open_item(0);
        let pr = "https://github.com/acme/app/pull/102".to_owned();
        assert_eq!(
            pane.take_open(),
            Some(Goto::WorkspaceOr("ws2".to_owned(), pr))
        );
        pane.toggle_done();
        pane.open_item(0);
        assert_eq!(
            pane.take_open(),
            Some(Goto::Url("https://github.com/acme/app/pull/101".to_owned()))
        );
    }

    #[test]
    fn a_closed_armada_stays_picked_and_its_rows_open_what_is_left_of_them() {
        let open = json!({"armadas": [{"name": "night", "mode": "pr", "paused": false,
            "items": [item(1, "running", &[])]}]});
        let closed =
            json!({"armadas": [], "closed": [{"name": "night", "closedAt": 5, "total": 2}]});
        let summary = json!({"name": "night", "closedAt": 5,
        "totals": {"steps": {"done": 3, "total": 4, "failed": 0}, "checks": {"run": 5, "failed": 1},
            "prs": 1, "prsFailing": 1, "tokens": 1000, "tookMs": 9000, "needs": 0},
        "rows": [
            {"key": "app#1", "title": "a", "status": "merged", "workspace": "w1", "removed": true,
                "recorded": true, "prs": [{"number": 7, "state": "MERGED", "passed": 0, "pending": 0,
                    "failing": ["ci"]}]},
            {"key": "app#2", "title": "b", "status": "running", "workspace": "w2"},
            {"key": "app#3", "title": "c", "status": "merged", "workspace": "w3", "removed": true,
                "prs": [{"number": 9, "url": "u9", "passed": 0, "pending": 0}]},
        ]});
        let mut pane = ArmadaPane::default();
        pane.refresh(&Body(open.to_string()));
        assert_eq!(pane.summary_key(), None);
        let toggle = Key {
            name: "s".to_owned(),
            modifiers: Modifiers::NONE,
        };
        pane.key(&toggle);
        assert!(pane.shows_summary());
        pane.key(&toggle);

        pane.refresh(&Body(closed.to_string()));
        let key = ViewKey::ArmadaSummary("night".to_owned());
        assert_eq!(pane.unread_summary(), Some(key.clone()));
        assert!(pane.refresh_summary(&Body(summary.to_string()), &key));

        let shown = pane.summary().expect("read");
        let totals: Vec<_> = shown.totals.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(
            totals,
            [
                "3 tickets",
                "3 of 4 steps",
                "PRs: 1, 1 failing",
                "5 checks, 1 failed",
                "1000 tokens",
                "took 9.0s",
                "CI est. not recorded \u{b7} token cost not recorded \u{b7} total cost not recorded \u{b7} total time not recorded",
                "needs you: 0"
            ]
        );
        assert_eq!(
            shown.rows[0].prs[0].state.text,
            "merged \u{b7} CI 1 failing"
        );
        pane.open_row(0);
        assert_eq!(pane.take_open(), Some(Goto::Finished("w1".to_owned())));
        pane.open_row(1);
        assert_eq!(pane.take_open(), Some(Goto::Workspace("w2".to_owned())));
        // its record was pruned, so only the PR is left to open
        pane.open_row(2);
        assert_eq!(pane.take_open(), Some(Goto::Url("u9".to_owned())));
    }

    #[test]
    fn a_pick_made_before_the_first_read_stands() {
        let mut pane = ArmadaPane::default();
        pane.select("night");

        pane.refresh(&Down);

        assert_eq!(pane.selected(), Some("night"));
    }

    #[test]
    fn the_focus_is_marked_and_set_or_cleared_only_where_it_applies() {
        let view = json!({"armadas": [{"name": "night", "mode": "pr", "paused": false, "focus": "app#2",
            "items": [item(1, "merged", &[]), item(2, "running", &[1]), item(3, "pending", &[2])]}]});
        let mut pane = ArmadaPane::default();
        pane.refresh(&Body(view.to_string()));

        let detail = pane.detail().expect("picked");
        let marks: Vec<_> = detail
            .rows
            .iter()
            .map(|row| (row.number.as_str(), row.focus, row.focusable()))
            .collect();
        assert_eq!(marks, [("#2", true, false), ("#3", false, true)]);
        assert!(detail.focused);
        let nodes: Vec<bool> = pane
            .graph()
            .expect("picked")
            .nodes
            .iter()
            .map(|node| node.focus)
            .collect();
        assert_eq!(nodes, [true, false]);

        pane.focus("app#3");
        assert_eq!(
            pane.take_call(),
            Some(armada_focus_call("night", Some("app#3")))
        );
        pane.focus("app#1");
        assert_eq!(pane.take_call(), None);
        pane.clear_focus();
        assert_eq!(pane.take_call(), Some(armada_focus_call("night", None)));
    }

    #[test]
    fn pause_and_retry_post_only_where_they_apply() {
        let mut pane = pane();

        pane.toggle_pause();
        assert_eq!(pane.take_call(), Some(armada_pause_call("night", true)));
        pane.retry("app#3");
        assert_eq!(pane.take_call(), None);
        pane.retry("app#2");
        assert_eq!(pane.take_call(), Some(armada_retry_call("night", "app#2")));

        let down = Key {
            name: "j".to_owned(),
            modifiers: Modifiers::NONE,
        };
        pane.key(&down);
        pane.key(&down);
        pane.toggle_pause();
        let call = pane.take_call();
        assert_eq!((pane.selected(), call), (Some("done"), None));
    }

    #[test]
    fn a_priority_step_posts_the_next_value_for_an_unfinished_armada() {
        let mut pane = pane();

        pane.reprioritise(-1);
        let raised = pane.take_call();
        pane.reprioritise(1);
        let lowered = pane.take_call();
        pane.select("done");
        pane.reprioritise(1);

        assert_eq!(
            (raised, lowered, pane.take_call()),
            (
                Some(armada_priority_call("night", 1)),
                Some(armada_priority_call("night", 3)),
                None
            )
        );
    }
}
