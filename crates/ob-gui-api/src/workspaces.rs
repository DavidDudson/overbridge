use crate::HoldFace;
use crate::theme::Token;
use std::collections::{BTreeMap, BTreeSet};

use crate::armada::ArmadaHead;
use crate::ci::{ClaimJobs, HeaderJob};
use crate::fuzzy::Query;
use crate::history::History;
use crate::steps::StepList;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Busy,
    Waiting,
    Idle,
    Done,
    Away,
}

impl Activity {
    /// `busy`, `bg`, `waiting`, `done`, `idle`, `empty`; any other name, `end` among them, is `Away`.
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name {
            "busy" | "bg" => Self::Busy,
            "waiting" | "login" => Self::Waiting,
            "done" => Self::Done,
            "idle" | "empty" => Self::Idle,
            _ => Self::Away,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ci {
    Passing,
    Failing,
    Pending,
}

impl Ci {
    /// `success`, `failure`, `error`, `pending`, `expected`; `None` for any other.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "success" => Some(Self::Passing),
            "failure" | "error" => Some(Self::Failing),
            "pending" | "expected" => Some(Self::Pending),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub repo: String,
    pub branch: Option<String>,
    pub pr: Option<u64>,
    /// Every PR of the stack, bottom first; empty when unstacked.
    pub stack: Vec<u64>,
    pub ci: Option<Ci>,
    pub failing: Vec<String>,
    pub jobs: Option<ClaimJobs>,
    /// Each check of the PR; empty when the server holds no list.
    pub job_list: Vec<HeaderJob>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Priority {
    pub name: String,
    pub icon: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextUse {
    /// 0 through 100.
    pub pct: u64,
    pub compacted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// In lifecycle order.
    pub cells: Vec<String>,
    pub current: String,
    pub mergeable: bool,
    pub closed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastTurn {
    /// Absent while the turn runs.
    pub ms: Option<u64>,
    pub edits: u64,
}

/// Acceptance criteria and dropped tasks are in neither number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskTally {
    pub done: u64,
    pub total: u64,
}

/// What the inbox and task list still hold, all zero when the server says nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tallies {
    /// Unread events delivery gave up on.
    pub inbox_stuck: u64,
    pub left: u64,
    pub blocked: u64,
    pub acs_open: u64,
    /// Met or skipped.
    pub acs_settled: u64,
    /// Review findings nothing has decided yet.
    pub feedback_open: u64,
    /// Fixed or skipped.
    pub feedback_settled: u64,
}

/// Each part is absent when the server does not know it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Face {
    /// Whole days idle, on a draft-only workspace past `icebox.idle-days`.
    pub idle_days: Option<u64>,
    pub title: Option<String>,
    pub item: Option<String>,
    pub item_url: Option<String>,
    pub priority: Option<Priority>,
    pub context: Option<ContextUse>,
    pub detail: Option<String>,
    /// The longest-waiting one.
    pub ask: Option<String>,
    pub progress: Option<Progress>,
    /// None from a server that predates the step list.
    pub steps: Option<StepList>,
    pub errors: u64,
    /// Why the last removal failed.
    pub remove_error: Option<String>,
    pub turn: Option<LastTurn>,
    pub inbox: u64,
    /// The agent's login expired, so the user must `/login`.
    pub logged_out: bool,
    /// None with no task to count.
    pub task_tally: Option<TaskTally>,
    pub tallies: Tallies,
    /// None for a running workspace, or from a server that predates it.
    pub hold: Option<HoldFace>,
    pub state_look: StateLook,
}

/// What the user's config renames or recolours of the card's state group; empty keeps the compiled-in look.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StateLook {
    pub label: Option<String>,
    pub ink: Option<Token>,
    /// The colours set for the states a plate can borrow from another group: a stalled card, an attaching one and a
    /// finished armada.
    pub stuck: Option<Token>,
    pub idle: Option<Token>,
    pub done: Option<Token>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts of one card"
)]
pub struct Card {
    pub ws: String,
    pub activity: Activity,
    pub claims: Vec<Claim>,
    pub iceboxed: bool,
    pub blocked: bool,
    /// Reviews someone's PR.
    pub review: bool,
    /// Sidebar group key, and when the wait began; none from a server that predates them.
    pub group: Option<String>,
    pub waiting_since: Option<u64>,
    pub face: Face,
    /// A card without one is always shown.
    pub block: Option<String>,
    /// None with nothing to say.
    pub tasks: Option<String>,
    /// Epoch ms.
    pub since: Option<u64>,
    /// Working or waiting on others, so the focused view leaves it out.
    pub background: bool,
}

impl Card {
    /// What a search reads: the name, title, ticket, and each claim's repo, branch and PR numbers.
    fn searched(&self) -> Vec<String> {
        let claimed = self.claims.iter().flat_map(|claim| {
            let numbers = claim.pr.iter().chain(&claim.stack);

            std::iter::once(claim.repo.clone())
                .chain(claim.branch.clone())
                .chain(numbers.map(|number| format!("#{number}")))
        });

        std::iter::once(self.ws.clone())
            .chain(self.face.title.clone())
            .chain(self.face.item.clone())
            .chain(claimed)
            .collect()
    }
}

/// Which cards the list shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Listing {
    #[default]
    All,
    /// All but the reviews.
    Own,
    Reviews,
    Nothing,
}

impl Listing {
    #[must_use]
    pub const fn admits(self, card: &Card) -> bool {
        match self {
            Self::All => true,
            Self::Own => !card.review,
            Self::Reviews => card.review,
            Self::Nothing => false,
        }
    }
}

/// Stops at either end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
    First,
    Last,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row<'a> {
    /// The line over the armadas, and over what is outside them.
    Label(&'static str),
    Armada {
        head: &'a ArmadaHead,
        open: bool,
        selected: bool,
    },
    Head {
        block: &'a str,
        open: bool,
        /// Shown or not.
        count: usize,
        selected: bool,
    },
    Card {
        card: &'a Card,
        selected: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Stop {
    Card(String),
    Fold(String),
    Armada(String),
}

/// What a card is listed under: its armada, else its block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section<'a> {
    Armada(&'a ArmadaHead),
    Block(&'a str),
}

impl Section<'_> {
    /// The stop on its head.
    fn head(self) -> Stop {
        match self {
            Self::Armada(head) => Stop::Armada(head.name.clone()),
            Self::Block(block) => Stop::Fold(block.to_owned()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LimitWindow {
    /// 0 through 100.
    pub pct: u64,
    /// Epoch ms.
    pub resets_at: u64,
    /// None when the server does not say.
    pub risk: Option<LimitRisk>,
    /// The percent projected at reset.
    pub projected: Option<u64>,
}

/// How likely a usage limit is to run out before it resets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitRisk {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainState {
    Passing,
    Failing,
    Running,
}

/// Ordered worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CheckResult {
    Failed,
    Running,
    Passed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainCheck {
    pub name: String,
    pub workflow: Option<String>,
    pub result: CheckResult,
    /// Epoch ms.
    pub started_at: Option<u64>,
    /// Epoch ms.
    pub completed_at: Option<u64>,
    pub url: Option<String>,
    /// Names of the same workflow's checks this one waits on.
    pub needs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainCi {
    pub repo: String,
    pub state: MainState,
    pub branch: Option<String>,
    pub head: Option<String>,
    /// The head commit's page.
    pub url: Option<String>,
    /// Epoch ms the checks were read.
    pub at: Option<u64>,
    pub checks: Vec<MainCheck>,
    /// Checks the server did not read.
    pub unread: u64,
}

/// Each part is absent when the server does not know it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerFacts {
    pub version: Option<String>,
    pub five_hour: Option<LimitWindow>,
    pub weekly: Option<LimitWindow>,
    pub mains: Vec<MainCi>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspaces {
    /// In list order; the cards of a block are adjacent.
    cards: Vec<Card>,
    /// In list order; their members' cards lead `cards`, in the same order.
    armadas: Vec<ArmadaHead>,
    /// The armadas the user folded or unfolded; the rest are open until finished.
    armada_folds: BTreeMap<String, bool>,
    open: BTreeSet<String>,
    /// While `grouped`: all blocks shown but these.
    folded: BTreeSet<String>,
    grouped: bool,
    selected: Option<Stop>,
    tabs: Vec<String>,
    history: History,
    focus: Option<String>,
    server: ServerFacts,
    /// Lists only the focused card and those not `background`.
    focus_only: bool,
    listing: Listing,
    /// While not empty, only the cards it finds are listed, their sections open.
    query: Query,
    /// Every focused name, the latest last.
    visited: Vec<String>,
}

impl Workspaces {
    #[must_use]
    pub fn new(cards: Vec<Card>) -> Self {
        let mut list = Self {
            cards,
            armadas: Vec::new(),
            armada_folds: BTreeMap::new(),
            open: BTreeSet::new(),
            folded: BTreeSet::new(),
            grouped: false,
            selected: None,
            tabs: Vec::new(),
            history: History::default(),
            focus: None,
            server: ServerFacts::default(),
            focus_only: false,
            listing: Listing::All,
            query: Query::default(),
            visited: Vec::new(),
        };
        list.selected = list.stops().into_iter().next();
        list
    }

    #[must_use]
    pub fn with_open(mut self, block: &str) -> Self {
        self.open.insert(block.to_owned());
        self.selected = self.stops().into_iter().next();
        self
    }

    /// Folded blocks included.
    #[must_use]
    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    #[must_use]
    pub const fn server(&self) -> &ServerFacts {
        &self.server
    }

    pub fn set_server(&mut self, server: ServerFacts) {
        self.server = server;
    }

    /// Folded blocks included.
    pub fn shown(&self) -> impl Iterator<Item = &Card> {
        self.cards.iter().filter(|card| self.shows(card))
    }

    #[must_use]
    pub const fn query(&self) -> &Query {
        &self.query
    }

    /// Selects the first workspace found. Folds are left as they are, so clearing restores them.
    pub fn search(&mut self, typed: &str) {
        let query = Query::new(typed);

        if query == self.query {
            return;
        }
        let at = self.position(&self.stops()).unwrap_or(0);

        self.query = query;
        if !self.query.is_empty() {
            self.selected = None;
        }
        self.settle(if self.query.is_empty() { at } else { 0 });
    }

    fn is_open(&self, block: &str) -> bool {
        if !self.query.is_empty() {
            true
        } else if self.grouped {
            !self.folded.contains(block)
        } else {
            self.open.contains(block)
        }
    }

    fn armadas_listed(&self) -> &[ArmadaHead] {
        match self.listing {
            Listing::All | Listing::Own => &self.armadas,
            Listing::Reviews | Listing::Nothing => &[],
        }
    }

    #[must_use]
    pub fn armadas(&self) -> &[ArmadaHead] {
        self.armadas_listed()
    }

    /// The armadas with a head to draw: a search leaves out those it finds nothing in.
    fn armadas_drawn(&self) -> impl Iterator<Item = &ArmadaHead> {
        self.armadas_listed()
            .iter()
            .filter(|head| self.query.is_empty() || self.crew(head).next().is_some())
    }

    fn armada_of(&self, card: &Card) -> Option<&ArmadaHead> {
        self.armadas_listed()
            .iter()
            .find(|head| head.members.contains(&card.ws))
    }

    #[must_use]
    pub fn in_armada(&self, card: &Card) -> bool {
        self.armada_of(card).is_some()
    }

    fn section_of<'a>(&'a self, card: &'a Card) -> Option<Section<'a>> {
        self.armada_of(card)
            .map(Section::Armada)
            .or_else(|| card.block.as_deref().map(Section::Block))
    }

    fn armada_open(&self, head: &ArmadaHead) -> bool {
        !self.query.is_empty()
            || self
                .armada_folds
                .get(&head.name)
                .copied()
                .unwrap_or_else(|| !head.finished())
    }

    /// False for a name with no head.
    #[must_use]
    pub fn armada_is_open(&self, name: &str) -> bool {
        self.armadas
            .iter()
            .find(|head| head.name == name)
            .is_some_and(|head| self.armada_open(head))
    }

    fn section_open(&self, section: Section<'_>) -> bool {
        match section {
            Section::Armada(head) => self.armada_open(head),
            Section::Block(block) => self.is_open(block),
        }
    }

    /// Its cards that show, in list order.
    fn crew<'a>(&'a self, head: &'a ArmadaHead) -> impl Iterator<Item = &'a Card> {
        self.cards
            .iter()
            .filter(|card| head.members.contains(&card.ws) && self.shows(card))
    }

    fn shows(&self, card: &Card) -> bool {
        self.listing.admits(card) && self.in_view(card) && self.matches(card)
    }

    fn matches(&self, card: &Card) -> bool {
        self.query.is_empty() || self.query.finds(&card.searched())
    }

    fn in_view(&self, card: &Card) -> bool {
        !self.focus_only || !card.background || self.focus.as_deref() == Some(card.ws.as_str())
    }

    #[must_use]
    pub const fn listing(&self) -> Listing {
        self.listing
    }

    pub fn set_listing(&mut self, listing: Listing) {
        let at = self.position(&self.stops()).unwrap_or(0);

        self.listing = listing;
        if self.focus.is_none() && matches!(listing, Listing::Own | Listing::Reviews) {
            self.focus = self.last_visited(listing);
        }
        // With nothing listed the selection waits for the list to come back.
        if listing != Listing::Nothing {
            self.settle(at);
        }
    }

    /// Moves focus off a card `listing` leaves out, to the open tab of it focused last, else to none.
    pub fn turn_to(&mut self, listing: Listing) {
        let left_out = self
            .focus
            .as_deref()
            .is_none_or(|ws| !self.card(ws).is_some_and(|card| listing.admits(card)));
        if left_out {
            self.focus = self.last_visited(listing);
        }
        self.set_listing(listing);
        if let Some(name) = self.focus.clone() {
            self.point_at(&name);
        }
    }

    /// Fleet's pick, opened: the first of `wanted` that is one of your own and not iceboxed, else the focused own one,
    /// else the one focused last, else the first in list order that is not iceboxed. `passed_over`, a tab just closed,
    /// is picked only with nothing else. None with none of those.
    pub fn open_own<'a>(
        &mut self,
        wanted: impl IntoIterator<Item = &'a str>,
        passed_over: Option<&str>,
    ) -> Option<&str> {
        let own = |ws: &str| self.card(ws).is_some_and(|card| Listing::Own.admits(card));
        let awake = |card: &&Card| Listing::Own.admits(card) && !card.iceboxed;
        let other = |ws: &str| Some(ws) != passed_over;
        let name = wanted
            .into_iter()
            .find(|ws| other(ws) && self.card(ws).as_ref().is_some_and(awake))
            .or_else(|| self.focused().filter(|ws| own(ws)))
            .map(str::to_owned)
            .or_else(|| self.last_visited(Listing::Own))
            .or_else(|| {
                self.cards
                    .iter()
                    .filter(awake)
                    .find(|card| other(&card.ws))
                    .map(|card| card.ws.clone())
            })
            .or_else(|| passed_over.filter(|ws| own(ws)).map(str::to_owned))?;

        self.open(&name)
    }

    fn last_visited(&self, listing: Listing) -> Option<String> {
        self.visited
            .iter()
            .rev()
            .find(|ws| {
                self.tabs.contains(ws) && self.card(ws).is_some_and(|card| listing.admits(card))
            })
            .cloned()
    }

    fn pass_focus(&mut self, at: usize, review: bool) {
        self.focus = self.successor(at, review);
        if let Some(name) = self.focus.clone() {
            self.remember(&name);
        }
    }

    /// The focused name, unless the list leaves it out.
    #[must_use]
    pub fn focused_listed(&self) -> Option<&str> {
        self.focused()
            .filter(|ws| self.card(ws).is_some_and(|card| self.listing.admits(card)))
    }

    #[must_use]
    pub fn is_review_focused(&self) -> bool {
        self.focused()
            .and_then(|ws| self.card(ws))
            .is_some_and(|card| card.review)
    }

    /// The tab to focus after the one at `at` went: the next of its kind, else the last of it.
    fn successor(&self, at: usize, review: bool) -> Option<String> {
        let kind = |ws: &&String| self.card(ws).is_some_and(|card| card.review == review);

        self.tabs
            .iter()
            .skip(at)
            .find(kind)
            .or_else(|| self.tabs.iter().rfind(kind))
            .cloned()
    }

    pub fn toggle_focus_only(&mut self) {
        let at = self.position(&self.stops()).unwrap_or(0);

        self.focus_only = !self.focus_only;
        self.settle(at);
    }

    /// None while the focused view is off.
    #[must_use]
    pub fn hidden(&self) -> Option<usize> {
        self.focus_only.then(|| {
            self.cards
                .iter()
                .filter(|card| self.listing.admits(card) && !self.in_view(card))
                .count()
        })
    }

    fn card_row<'a>(&'a self, card: &'a Card) -> Row<'a> {
        Row::Card {
            card,
            selected: matches!(&self.selected, Some(Stop::Card(ws)) if *ws == card.ws),
        }
    }

    #[must_use]
    pub fn rows(&self) -> Vec<Row<'_>> {
        let mut rows = Vec::with_capacity(self.cards.len());

        self.push_armadas(&mut rows);
        self.push_rest(&mut rows);
        rows
    }

    fn push_armadas<'a>(&'a self, rows: &mut Vec<Row<'a>>) {
        let mut heads = self.armadas_drawn().peekable();

        if heads.peek().is_some() {
            rows.push(Row::Label("Armadas"));
        }
        for head in heads {
            let open = self.armada_open(head);

            rows.push(Row::Armada {
                head,
                open,
                selected: matches!(&self.selected, Some(Stop::Armada(name)) if *name == head.name),
            });
            if open {
                rows.extend(self.crew(head).map(|card| self.card_row(card)));
            }
        }
    }

    /// The workspaces outside every armada, under their block heads.
    fn push_rest<'a>(&'a self, rows: &mut Vec<Row<'a>>) {
        let mut last: Option<&str> = None;
        let mut rest = self
            .cards
            .iter()
            .filter(|card| self.shows(card) && !self.in_armada(card))
            .peekable();

        if self.armadas_drawn().next().is_some() && rest.peek().is_some() {
            rows.push(Row::Label("Not in an armada"));
        }

        for card in rest {
            let block = card.block.as_deref();
            let open = block.is_none_or(|block| self.is_open(block));

            if let Some(block) = block.filter(|_| last != block) {
                rows.push(Row::Head {
                    block,
                    open,
                    count: self.count(block),
                    selected: matches!(&self.selected, Some(Stop::Fold(name)) if name == block),
                });
            }
            last = block;

            if open {
                rows.push(self.card_row(card));
            }
        }
    }

    /// None while a folded block's head is selected.
    #[must_use]
    pub fn selected(&self) -> Option<&Card> {
        match &self.selected {
            Some(Stop::Card(ws)) => self
                .card(ws)
                .filter(|card| self.listing.admits(card) && self.matches(card)),
            Some(Stop::Fold(_) | Stop::Armada(_)) | None => None,
        }
    }

    #[must_use]
    pub const fn on_fold(&self) -> bool {
        matches!(self.selected, Some(Stop::Fold(_) | Stop::Armada(_)))
    }

    #[must_use]
    pub fn tabs(&self) -> &[String] {
        &self.tabs
    }

    #[must_use]
    pub fn focused(&self) -> Option<&str> {
        self.focus.as_deref()
    }

    /// Opens no tab; false when the card is gone.
    pub fn point_at(&mut self, name: &str) -> bool {
        let Some(stop) = self.card(name).map(|card| self.stop_for(card)) else {
            return false;
        };
        self.selected = Some(stop);
        true
    }

    pub fn select(&mut self, step: Step) {
        let mut stops = self.stops();
        let last = stops.len().saturating_sub(1);
        // A selection that is not listed steps onto the first row.
        let to = match (step, self.position(&stops)) {
            (Step::Last, _) => last,
            (Step::First, _) | (Step::Next | Step::Previous, None) => 0,
            (Step::Next, Some(at)) => at.saturating_add(1).min(last),
            (Step::Previous, Some(at)) => at.saturating_sub(1),
        };

        self.selected = (to < stops.len()).then(|| stops.swap_remove(to));
    }

    /// The selection stays on the same workspace (on its block's head when folded), else the nearest row. Tabs of gone workspaces close; if the focused one closed, focus goes to the last tab.
    pub fn replace(&mut self, cards: Vec<Card>) {
        let at = self.position(&self.stops()).unwrap_or(0);

        self.swap(at, cards);
    }

    /// `replace`, with the armada heads the cards are listed under.
    pub fn replace_listed(&mut self, cards: Vec<Card>, armadas: Vec<ArmadaHead>) {
        let at = self.position(&self.stops()).unwrap_or(0);

        self.armadas = armadas;
        self.swap(at, cards);
    }

    fn swap(&mut self, at: usize, cards: Vec<Card>) {
        let review = self.is_review_focused();
        self.cards = cards;

        let cards = &self.cards;

        self.tabs
            .retain(|tab| cards.iter().any(|card| &card.ws == tab));
        if self
            .focus
            .as_ref()
            .is_some_and(|name| !self.tabs.contains(name))
        {
            self.pass_focus(self.tabs.len(), review);
        }
        // the focused card shows in any view, so the selection settles after focus moves
        self.settle(at);
    }

    /// Decorator groups start open; state blocks keep their folds. The selection is placed as in `replace`, counted over the heads the list had.
    pub fn regroup(&mut self, cards: Vec<Card>, armadas: Vec<ArmadaHead>, grouped: bool) {
        let at = self.position(&self.stops()).unwrap_or(0);

        self.armadas = armadas;
        self.grouped = grouped;
        self.folded.clear();
        self.swap(at, cards);
    }

    /// Why the armada item of this workspace is stalled.
    #[must_use]
    pub fn stall_of(&self, ws: &str) -> Option<&str> {
        self.armadas
            .iter()
            .find_map(|head| head.stalls.get(ws))
            .map(String::as_str)
    }

    /// This workspace holds the item its armada finishes first.
    #[must_use]
    pub fn is_focus_item(&self, ws: &str) -> bool {
        self.armadas
            .iter()
            .any(|head| head.focus.as_deref() == Some(ws))
    }

    /// A selection inside moves to the head, and from the head to the first card.
    pub fn toggle_fold(&mut self) {
        let head = match &self.selected {
            Some(Stop::Card(_)) | None => self
                .selected()
                .and_then(|card| self.section_of(card))
                .map(Section::head),
            Some(stop) => Some(stop.clone()),
        };

        self.toggle_head(head);
    }

    fn toggle_head(&mut self, head: Option<Stop>) {
        // A search shows every section open, so there is no fold to change.
        if !self.query.is_empty() {
            return;
        }
        match head {
            Some(Stop::Armada(name)) => self.toggle_armada(&name),
            Some(Stop::Fold(block)) => self.toggle_block(&block),
            Some(Stop::Card(_)) | None => {}
        }
    }

    /// As `toggle_block`, for an armada's head.
    pub fn toggle_armada(&mut self, name: &str) {
        if !self.query.is_empty() {
            return;
        }
        let at = self.position(&self.stops()).unwrap_or(0);
        let found = self
            .armadas
            .iter()
            .find(|head| head.name == name)
            .map(|head| {
                let first = self.crew(head).next().map(|card| card.ws.clone());

                (!self.armada_open(head), first)
            });
        let Some((opening, first)) = found else {
            return;
        };

        self.armada_folds.insert(name.to_owned(), opening);
        if opening {
            self.step_into(&Stop::Armada(name.to_owned()), first);
        }
        self.settle(at);
    }

    /// A selection on the head just opened moves to its first card.
    fn step_into(&mut self, head: &Stop, first: Option<String>) {
        if self.selected.as_ref() == Some(head)
            && let Some(first) = first
        {
            self.selected = Some(Stop::Card(first));
        }
    }

    /// Selects the card itself, opening its section when folded.
    pub fn reveal(&mut self, name: &str) {
        let folded = self
            .card(name)
            .and_then(|card| self.section_of(card))
            .filter(|section| !self.section_open(*section))
            .map(Section::head);

        self.toggle_head(folded);
        self.point_at(name);
    }

    pub fn toggle_block(&mut self, block: &str) {
        if !self.query.is_empty() {
            return;
        }
        let at = self.position(&self.stops()).unwrap_or(0);

        let opening = !self.is_open(block);
        let set = if self.grouped {
            &mut self.folded
        } else {
            &mut self.open
        };

        if !set.remove(block) {
            set.insert(block.to_owned());
        }
        if opening && matches!(&self.selected, Some(Stop::Fold(name)) if name == block) {
            self.selected = self.first_of(block).map(|card| Stop::Card(card.ws.clone()));
        }

        self.settle(at);
    }

    /// Falls back to the row at `at`.
    fn settle(&mut self, at: usize) {
        let mut stops = self.stops();
        let kept = match &self.selected {
            Some(Stop::Card(ws)) => self
                .card(ws)
                .filter(|card| self.shows(card))
                .map(|card| self.stop_for(card)),
            Some(stop) => stops.contains(stop).then(|| stop.clone()),
            None => None,
        };
        let last = stops.len().saturating_sub(1);

        self.selected =
            kept.or_else(|| (!stops.is_empty()).then(|| stops.swap_remove(at.min(last))));
    }

    fn card(&self, ws: &str) -> Option<&Card> {
        self.cards.iter().find(|card| card.ws == ws)
    }

    fn first_of(&self, block: &str) -> Option<&Card> {
        self.cards.iter().find(|card| {
            card.block.as_deref() == Some(block) && self.shows(card) && !self.in_armada(card)
        })
    }

    fn count(&self, block: &str) -> usize {
        self.cards
            .iter()
            .filter(|card| {
                card.block.as_deref() == Some(block) && self.shows(card) && !self.in_armada(card)
            })
            .count()
    }

    fn stop_for(&self, card: &Card) -> Stop {
        match self.section_of(card) {
            Some(Section::Armada(head)) if !self.armada_open(head) => {
                Stop::Armada(head.name.clone())
            }
            Some(Section::Block(block)) if !self.is_open(block) => Stop::Fold(block.to_owned()),
            Some(_) | None => Stop::Card(card.ws.clone()),
        }
    }

    fn stops(&self) -> Vec<Stop> {
        // An armada with no card to show stops on its head, folded or not.
        let armadas = self.armadas_drawn().flat_map(|head| {
            let crew: Vec<Stop> = self.crew(head).map(|card| self.stop_for(card)).collect();

            if crew.is_empty() {
                vec![Stop::Armada(head.name.clone())]
            } else {
                crew
            }
        });
        let mut stops: Vec<Stop> = armadas
            .chain(
                self.cards
                    .iter()
                    .filter(|card| self.shows(card) && !self.in_armada(card))
                    .map(|card| self.stop_for(card)),
            )
            .collect();

        stops.dedup();
        stops
    }

    fn position(&self, stops: &[Stop]) -> Option<usize> {
        stops
            .iter()
            .position(|stop| Some(stop) == self.selected.as_ref())
    }

    /// Opens a tab only once.
    pub fn open_selected(&mut self) -> Option<&str> {
        let name = self.selected()?.ws.clone();

        self.open(&name)
    }

    /// A focused tab passes focus to the one that followed it, else the last.
    pub fn close(&mut self, name: &str) {
        let Some(at) = self.tabs.iter().position(|tab| tab == name) else {
            return;
        };
        let row = self.position(&self.stops()).unwrap_or(0);
        let review = self.card(name).is_some_and(|card| card.review);

        self.tabs.remove(at);
        if self.focus.as_deref() == Some(name) {
            self.pass_focus(at, review);
            self.settle(row);
        }
    }

    #[must_use]
    pub fn title(&self) -> String {
        let waiting = self
            .cards
            .iter()
            .filter(|card| card.activity == Activity::Waiting && !card.iceboxed)
            .count();
        if waiting == 0 {
            "overbridge".to_owned()
        } else {
            format!("overbridge ({waiting} waiting)")
        }
    }

    pub fn close_focused(&mut self) {
        if let Some(name) = self.focus.clone() {
            self.close(&name);
        }
    }

    /// Wraps and skips iceboxed cards; `None` changes nothing. One in a folded block opens with the block's head selected.
    pub fn open_next_waiting(&mut self) -> Option<&str> {
        let count = self.cards.len();
        let after = self.anchor();
        let card = (1..=count).find_map(|offset| {
            let at = after.saturating_add(offset).checked_rem(count)?;
            let card = self.cards.get(at)?;
            (card.activity == Activity::Waiting && !card.iceboxed).then_some(card)
        })?;
        let name = card.ws.clone();

        self.open(&name)
    }

    /// 0-based in list order, iceboxed cards taking no number; past the last changes nothing.
    pub fn open_at(&mut self, index: usize) -> Option<&str> {
        let card = self.cards.iter().filter(|card| !card.iceboxed).nth(index)?;
        let name = card.ws.clone();

        self.open(&name)
    }

    /// Wraps and skips iceboxed cards. With nothing focused, the first (or last).
    pub fn open_step(&mut self, forward: bool) -> Option<&str> {
        let count = self.cards.len();
        let at = self
            .focus
            .as_deref()
            .and_then(|ws| self.cards.iter().position(|card| card.ws == ws));
        let start = at.unwrap_or_else(|| if forward { count.saturating_sub(1) } else { 0 });
        let step = if forward { 1 } else { count.saturating_sub(1) };
        let card = (1..=count).find_map(|turn| {
            let next = start
                .saturating_add(step.saturating_mul(turn))
                .checked_rem(count)?;

            self.cards.get(next).filter(|card| !card.iceboxed)
        })?;
        let name = card.ws.clone();

        self.open(&name)
    }

    /// `None` changes nothing. One in a folded block opens with the block's head selected.
    pub fn open(&mut self, name: &str) -> Option<&str> {
        let card = self.card(name)?;
        let name = card.ws.clone();

        self.selected = Some(self.stop_for(card));
        if !self.tabs.contains(&name) {
            self.tabs.push(name.clone());
        }
        self.visit(name);
        self.focus.as_deref()
    }

    fn remember(&mut self, name: &str) {
        self.visited.retain(|seen| seen != name);
        self.visited.push(name.to_owned());
    }

    fn visit(&mut self, name: String) {
        self.remember(&name);
        if let Some(left) = self.focus.replace(name)
            && self.focus.as_ref() != Some(&left)
        {
            self.history.visit(left);
        }
    }

    /// Closed tabs are skipped; with none left nothing changes.
    pub fn travel(&mut self, forward: bool) {
        let Some(here) = self.focus.as_deref() else {
            return;
        };
        let Some(name) = self.history.travel(forward, here, &self.tabs) else {
            return;
        };
        self.selected = self.card(&name).map(|card| self.stop_for(card));
        self.remember(&name);
        self.focus = Some(name);
    }

    /// Where a search starts after: the selected card; on a folded head, the block's focused card, else the card before it.
    fn anchor(&self) -> usize {
        let index = |ws: &str| self.cards.iter().position(|card| card.ws == ws);

        match &self.selected {
            Some(Stop::Card(ws)) => index(ws).unwrap_or(0),
            Some(stop @ (Stop::Fold(_) | Stop::Armada(_))) => {
                let inside = |card: &Card| self.stop_for(card) == *stop;

                self.focus
                    .as_deref()
                    .filter(|ws| self.card(ws).is_some_and(inside))
                    .and_then(index)
                    .unwrap_or_else(|| {
                        let first = self.cards.iter().position(inside).unwrap_or(0);

                        first
                            .checked_sub(1)
                            .unwrap_or_else(|| self.cards.len().saturating_sub(1))
                    })
            }
            None => 0,
        }
    }

    /// Wraps at the ends.
    pub fn cycle_tab(&mut self, forward: bool) {
        let count = self.tabs.len();
        let Some(at) = self
            .focus
            .as_deref()
            .and_then(|name| self.tabs.iter().position(|tab| tab == name))
        else {
            return;
        };
        let to = if forward {
            at.saturating_add(1).checked_rem(count).unwrap_or(0)
        } else if at == 0 {
            count.saturating_sub(1)
        } else {
            at.saturating_sub(1)
        };
        let at = self.position(&self.stops()).unwrap_or(0);

        if let Some(name) = self.tabs.get(to).cloned() {
            self.visit(name);
        }
        self.settle(at);
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Activity, ArmadaHead, Card, Ci, Claim, Face, Listing, Row, Step, Workspaces};

    fn card(ws: &str) -> Card {
        Card {
            ws: ws.to_owned(),
            activity: Activity::Idle,
            claims: Vec::new(),
            iceboxed: false,
            blocked: false,
            review: false,
            group: None,
            waiting_since: None,
            face: Face::default(),
            block: None,
            tasks: None,
            since: None,
            background: false,
        }
    }

    fn list(names: &[&str]) -> Workspaces {
        Workspaces::new(names.iter().map(|name| card(name)).collect())
    }

    fn selected(list: &Workspaces) -> Option<&str> {
        list.selected().map(|card| card.ws.as_str())
    }

    fn in_block(ws: &str, block: &str) -> Card {
        Card {
            block: Some(block.to_owned()),
            ..card(ws)
        }
    }

    /// `[block count]` is a head, `[+block count]` when open, `*` the selected row.
    fn drawn(list: &Workspaces) -> String {
        let mark = |selected| if selected { "*" } else { "" };

        list.rows()
            .into_iter()
            .map(|row| match row {
                Row::Label(label) => format!("<{label}>"),
                Row::Armada {
                    head,
                    open,
                    selected,
                } => {
                    let sign = if open { "+" } else { "" };

                    format!("{}{{{sign}{}}}", mark(selected), head.name)
                }
                Row::Head {
                    block,
                    open,
                    count,
                    selected,
                } => {
                    let sign = if open { "+" } else { "" };

                    format!("{}[{sign}{block} {count}]", mark(selected))
                }
                Row::Card { card, selected } => format!("{}{}", mark(selected), card.ws),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn blocks(cards: &[(&str, &str)]) -> Vec<Card> {
        cards
            .iter()
            .map(|(ws, block)| in_block(ws, block))
            .collect()
    }

    const MIXED: [(&str, &str); 4] = [("a", "you"), ("b", "on"), ("c", "on"), ("z", "rest")];

    fn head(name: &str, members: &[&str], landed: usize, total: usize) -> ArmadaHead {
        ArmadaHead {
            name: name.to_owned(),
            members: members.iter().map(|&ws| ws.to_owned()).collect(),
            landed,
            total,
            ..ArmadaHead::default()
        }
    }

    fn led() -> Workspaces {
        let mut list = Workspaces::new(Vec::new());

        list.replace_listed(
            blocks(&[("a", "on"), ("b", "on"), ("z", "rest")]),
            vec![head("x", &["a", "b"], 0, 3), head("done", &[], 2, 2)],
        );
        list.toggle_block("on");
        list.toggle_block("rest");
        list
    }

    #[test]
    fn armadas_head_their_workspaces_above_the_blocks_and_finished_ones_start_folded() {
        let mut list = led();
        list.select(Step::First);

        assert_eq!(
            drawn(&list),
            "<Armadas> {+x} *a b {done} <Not in an armada> [+rest 1] z"
        );

        list.toggle_fold();
        assert_eq!(
            drawn(&list),
            "<Armadas> *{x} {done} <Not in an armada> [+rest 1] z"
        );

        list.select(Step::Next);
        list.toggle_fold();
        assert_eq!(
            drawn(&list),
            "<Armadas> {x} *{+done} <Not in an armada> [+rest 1] z"
        );
    }

    #[test]
    fn numbers_count_down_the_drawn_list_with_folded_armadas_in_it() {
        let mut list = led();
        list.toggle_armada("x");

        assert_eq!(list.open_at(1), Some("b"));
        assert_eq!(list.open_at(2), Some("z"));

        list.reveal("a");
        assert_eq!(list.selected().map(|card| card.ws.as_str()), Some("a"));
    }

    #[test]
    fn reviews_list_no_armada_head() {
        let mut list = led();
        list.set_listing(Listing::Reviews);

        assert_eq!(drawn(&list), "");
    }

    #[test]
    fn only_the_open_block_shows_cards_and_selection_stops_on_folded_heads() {
        let mut list = Workspaces::new(blocks(&MIXED)).with_open("you");

        assert_eq!(drawn(&list), "[+you 1] *a [on 2] [rest 1]");

        list.select(Step::Next);
        assert_eq!(drawn(&list), "[+you 1] a *[on 2] [rest 1]");
        assert_eq!((list.on_fold(), list.selected()), (true, None));

        list.toggle_fold();
        assert_eq!(drawn(&list), "[+you 1] a [+on 2] *b c [rest 1]");

        list.select(Step::Next);
        list.toggle_fold();
        assert_eq!(drawn(&list), "[+you 1] a *[on 2] [rest 1]");

        // a head clicked elsewhere leaves the selection where it was
        list.toggle_block("rest");
        assert_eq!(drawn(&list), "[+you 1] a *[on 2] [+rest 1] z");
    }

    #[test]
    fn a_folded_block_stays_shut_and_takes_a_selection_that_moves_into_it() {
        let mut list = Workspaces::new(blocks(&MIXED)).with_open("you");

        list.open_selected();
        list.replace(blocks(&[
            ("a", "on"),
            ("b", "on"),
            ("d", "on"),
            ("z", "rest"),
        ]));

        assert_eq!(drawn(&list), "*[on 3] [rest 1]");
        assert_eq!(
            (list.tabs(), list.focused()),
            (&["a".to_owned()][..], Some("a"))
        );
    }

    #[test]
    fn the_next_waiting_workspace_is_found_inside_a_folded_block() {
        let waiting = |ws, block| Card {
            activity: Activity::Waiting,
            ..in_block(ws, block)
        };
        let mut list = Workspaces::new(vec![
            waiting("a", "you"),
            waiting("b", "on"),
            waiting("c", "on"),
        ])
        .with_open("you");

        for expect in ["b", "c", "a", "b"] {
            assert_eq!(list.open_next_waiting(), Some(expect));
        }
        assert_eq!(drawn(&list), "[+you 1] a *[on 2]");
        assert_eq!(list.title(), "overbridge (3 waiting)");
    }

    #[test]
    fn the_focused_view_leaves_out_background_cards_but_keeps_the_focused_one() {
        let background = |ws| Card {
            background: true,
            ..in_block(ws, "active")
        };
        let mut list =
            Workspaces::new(vec![in_block("a", "you"), background("b"), background("c")])
                .with_open("you")
                .with_open("active");

        list.open("c");
        list.open("b");
        list.toggle_focus_only();
        assert_eq!(drawn(&list), "[+you 1] a [+active 1] *b");
        assert_eq!(list.hidden(), Some(1));
        // a head badges only these
        let shown: Vec<&str> = list.shown().map(|card| card.ws.as_str()).collect();
        assert_eq!(shown, ["a", "b"]);

        list.cycle_tab(false);
        assert_eq!(drawn(&list), "[+you 1] a [+active 1] *c");

        list.close("c");
        list.close("b");
        assert_eq!(drawn(&list), "[+you 1] *a");
        assert_eq!(list.hidden(), Some(2));

        list.toggle_focus_only();
        assert_eq!(drawn(&list), "[+you 1] *a [+active 2] b c");
        assert_eq!(list.hidden(), None);

        // the focused card goes and focus falls to one the view only now shows
        list.open("b");
        list.open("c");
        list.toggle_focus_only();
        list.replace(vec![background("b")]);
        assert_eq!(drawn(&list), "[+active 1] *b");
    }

    #[test]
    fn decorator_groups_start_open_and_the_state_blocks_keep_their_folds() {
        let mut list = Workspaces::new(blocks(&MIXED)).with_open("you");

        list.select(Step::Last);
        list.regroup(blocks(&[("a", "core"), ("b", "web")]), Vec::new(), true);
        assert_eq!(drawn(&list), "[+core 1] a [+web 1] *b");

        list.select(Step::First);
        assert_eq!(drawn(&list), "[+core 1] *a [+web 1] b");

        list.toggle_fold();
        assert_eq!(drawn(&list), "*[core 1] [+web 1] b");

        list.regroup(blocks(&MIXED), Vec::new(), false);
        assert_eq!(drawn(&list), "[+you 1] *a [on 2] [rest 1]");
    }

    #[test]
    fn selection_stops_at_both_ends() {
        let mut list = list(&["a", "b", "c"]);
        let steps = [
            (Step::Previous, "a"),
            (Step::Next, "b"),
            (Step::Next, "c"),
            (Step::Next, "c"),
            (Step::First, "a"),
            (Step::Last, "c"),
        ];
        for (step, expect) in steps {
            list.select(step);
            assert_eq!(selected(&list), Some(expect), "{step:?}");
        }
        let mut empty = Workspaces::new(Vec::new());
        empty.select(Step::Last);
        assert_eq!(selected(&empty), None);
    }

    #[test]
    fn a_refresh_keeps_the_selection_and_drops_gone_tabs() {
        let mut list = list(&["a", "b", "c"]);
        list.select(Step::Next);
        list.open_selected();
        list.select(Step::Last);
        list.open_selected();
        list.replace(vec![card("c"), card("a")]);
        assert_eq!(selected(&list), Some("c"));
        assert_eq!(list.tabs(), ["c".to_owned()]);
        assert_eq!(list.focused(), Some("c"));
        list.select(Step::Last);
        list.replace(vec![card("x")]);
        assert_eq!(selected(&list), Some("x"));
        assert_eq!(list.focused(), None);
    }

    #[test]
    fn open_by_name_focuses_that_card_and_an_unknown_name_changes_nothing() {
        let mut list = Workspaces::new(vec![card("a"), card("b")]);

        assert_eq!(list.open("b"), Some("b"));
        let opened = list.clone();
        assert_eq!(list.open("gone"), None);

        assert_eq!(list, opened);
        assert_eq!(
            (selected(&list), list.tabs()),
            (Some("b"), &["b".to_owned()][..])
        );
    }

    #[test]
    fn opening_twice_focuses_without_a_second_tab() {
        let mut list = list(&["a", "b"]);
        assert_eq!(list.open_selected(), Some("a"));
        list.select(Step::Next);
        list.open_selected();
        list.select(Step::First);
        assert_eq!(list.open_selected(), Some("a"));
        assert_eq!(list.tabs(), ["a".to_owned(), "b".to_owned()]);
    }

    #[test]
    fn tabs_cycle_with_wrap_and_close_hands_focus_on() {
        let mut list = list(&["a", "b", "c"]);
        for step in [Step::First, Step::Next, Step::Next] {
            list.select(step);
            list.open_selected();
        }
        let moves = [(true, "a"), (true, "b"), (false, "a"), (false, "c")];
        for (forward, expect) in moves {
            list.cycle_tab(forward);
            assert_eq!(list.focused(), Some(expect));
        }
        list.close("c");
        assert_eq!(list.focused(), Some("b"));
        list.close("zzz");
        list.close("a");
        list.close("b");
        assert_eq!((list.focused(), list.tabs().len()), (None, 0));
    }

    #[test]
    fn travel_walks_the_tabs_visited_skipping_closed_ones() {
        let mut list = list(&["a", "b", "c", "d"]);
        for name in ["a", "b", "b", "c"] {
            list.open(name);
        }
        // forward says which way; the second value is the tab in front after it
        let walk = |list: &mut Workspaces, moves: &[(bool, &str)]| {
            for (forward, expect) in moves {
                list.travel(*forward);
                assert_eq!(
                    (list.focused(), selected(list)),
                    (Some(*expect), Some(*expect))
                );
            }
        };

        walk(
            &mut list,
            &[
                (false, "b"),
                (false, "a"),
                (false, "a"),
                (true, "b"),
                (true, "c"),
                (true, "c"),
            ],
        );

        // a tab picked from the middle drops the way forward
        walk(&mut list, &[(false, "b")]);
        list.open("d");
        walk(&mut list, &[(true, "d"), (false, "b")]);

        list.close("a");
        walk(&mut list, &[(false, "b"), (true, "d")]);

        list.cycle_tab(true);
        assert_eq!(list.focused(), Some("b"));
        walk(&mut list, &[(false, "d")]);
    }

    #[test]
    fn the_next_waiting_workspace_opens_wrapping_past_iceboxed_cards() {
        let mut list = Workspaces::new(
            [
                ("a", Activity::Waiting, false),
                ("b", Activity::Busy, false),
                ("c", Activity::Waiting, true),
                ("d", Activity::Waiting, false),
            ]
            .map(|(ws, activity, iceboxed)| Card {
                activity,
                iceboxed,
                ..card(ws)
            })
            .to_vec(),
        );
        for expect in ["d", "a", "d"] {
            assert_eq!(list.open_next_waiting(), Some(expect));
            assert_eq!(list.focused(), Some(expect));
        }
        let mut quiet = Workspaces::new(vec![card("a")]);
        assert_eq!(quiet.open_next_waiting(), None);
    }

    /// Opened tabs, wanted, a tab just closed, the pick.
    type Pick<'a> = (&'a [&'a str], &'a [&'a str], Option<&'a str>, &'a str);

    #[test]
    fn your_own_pick_is_the_wanted_then_the_shown_then_the_last_visited_then_the_first() {
        let cards = || {
            vec![
                Card {
                    iceboxed: true,
                    ..card("ice")
                },
                Card {
                    review: true,
                    ..card("theirs")
                },
                card("a"),
                card("b"),
                card("c"),
            ]
        };
        let table: [Pick<'_>; 7] = [
            (&[], &[], None, "a"),
            (&[], &["b"], None, "b"),
            (&["b"], &["c"], None, "c"),
            (&["b"], &["theirs", "gone", "ice", "c"], None, "c"),
            (&["b", "theirs"], &[], None, "b"),
            (&[], &[], Some("a"), "b"),
            (&[], &["b"], Some("b"), "a"),
        ];
        for (opened, wanted, closed, expect) in table {
            let mut list = Workspaces::new(cards());
            for ws in opened {
                list.open(ws);
            }
            let picked = list.open_own(wanted.iter().copied(), closed);

            assert_eq!(picked, Some(expect), "{opened:?} {wanted:?}");
        }
    }

    #[test]
    fn your_own_pick_opens_nothing_when_there_are_only_reviews_or_frozen() {
        let mut list = Workspaces::new(vec![
            Card {
                iceboxed: true,
                ..card("ice")
            },
            Card {
                review: true,
                ..card("theirs")
            },
        ]);

        assert_eq!(list.open_own([], None), None);
        assert_eq!(list.tabs(), Vec::<String>::new());
    }

    #[test]
    fn the_title_counts_waiting_agents_that_are_not_iceboxed() {
        let cards = [
            (Activity::Waiting, false),
            (Activity::Waiting, true),
            (Activity::Waiting, false),
            (Activity::Busy, false),
        ]
        .map(|(activity, iceboxed)| Card {
            activity,
            iceboxed,
            ..card("w")
        });
        assert_eq!(Workspaces::new(cards[1..2].to_vec()).title(), "overbridge");
        assert_eq!(
            Workspaces::new(cards.to_vec()).title(),
            "overbridge (2 waiting)"
        );
    }

    #[test]
    fn closing_the_focused_tab_focuses_its_neighbour() {
        let mut list = list(&["a", "b"]);
        list.close_focused();
        for step in [Step::First, Step::Next] {
            list.select(step);
            list.open_selected();
        }
        list.close_focused();
        assert_eq!((list.focused(), list.tabs().len()), (Some("a"), 1));
        list.close_focused();
        assert_eq!(list.focused(), None);
    }

    fn numbered() -> Workspaces {
        Workspaces::new(vec![
            in_block("a", "on"),
            Card {
                iceboxed: true,
                ..in_block("ice", "on")
            },
            in_block("b", "on"),
            in_block("c", "rest"),
        ])
        .with_open("on")
    }

    #[test]
    fn a_number_opens_the_workspace_at_that_place_in_list_order() {
        let cases = [(0, Some("a")), (1, Some("b")), (2, Some("c")), (3, None)];
        for (index, expect) in cases {
            let mut list = numbered();

            assert_eq!(list.open_at(index), expect, "{index}");
            assert_eq!(list.focused(), expect, "{index}");
        }
        let mut list = numbered();
        for index in [1, 2, 1] {
            list.open_at(index);
        }
        assert_eq!(list.tabs(), ["b".to_owned(), "c".to_owned()]);
        assert_eq!(drawn(&list), "[+on 3] a ice *b [rest 1]");
    }

    #[test]
    fn a_step_opens_the_neighbouring_workspace_and_wraps() {
        let cases: [(bool, &[&str]); 2] = [
            (true, &["a", "b", "c", "a"]),
            (false, &["c", "b", "a", "c"]),
        ];
        for (forward, expected) in cases {
            let mut list = numbered();

            for expect in expected {
                assert_eq!(list.open_step(forward), Some(*expect), "{forward}");
            }
        }
        assert_eq!(Workspaces::new(Vec::new()).open_step(true), None);
    }

    #[test]
    fn names_map_to_activity_and_ci() {
        let activities = [
            ("busy", Activity::Busy),
            ("bg", Activity::Busy),
            ("waiting", Activity::Waiting),
            ("done", Activity::Done),
            ("idle", Activity::Idle),
            ("empty", Activity::Idle),
            ("end", Activity::Away),
            ("later", Activity::Away),
        ];
        for (name, expect) in activities {
            assert_eq!(Activity::from_name(name), expect, "{name}");
        }
        let checks = [
            ("success", Some(Ci::Passing)),
            ("failure", Some(Ci::Failing)),
            ("error", Some(Ci::Failing)),
            ("pending", Some(Ci::Pending)),
            ("skipped", None),
        ];
        for (name, expect) in checks {
            assert_eq!(Ci::from_name(name), expect, "{name}");
        }
    }

    fn mixed() -> Workspaces {
        let review = |ws| Card {
            review: true,
            ..card(ws)
        };

        Workspaces::new(vec![card("a"), review("r"), card("b")])
    }

    fn listed(list: &Workspaces) -> Vec<&str> {
        list.shown().map(|card| card.ws.as_str()).collect()
    }

    #[test]
    fn a_search_lists_matches_in_folded_blocks_and_clearing_restores_the_folds() {
        let mut list = Workspaces::new(blocks(&[
            ("alpha", "on"),
            ("beta", "rest"),
            ("gamma", "rest"),
        ]))
        .with_open("on");
        let before = drawn(&list);

        list.search("ta");
        let found = drawn(&list);
        list.toggle_fold();
        list.search("");

        assert_eq!(
            (before.as_str(), found.as_str(), drawn(&list).as_str()),
            (
                "[+on 1] *alpha [rest 2]",
                "[+rest 1] *beta",
                "[+on 1] alpha *[rest 2]"
            )
        );
    }

    #[test]
    fn selection_moves_only_over_what_a_search_found() {
        let mut list = list(&["ab-one", "other", "ab-two"]);

        list.search("ab");
        let first = selected(&list).map(str::to_owned);
        list.select(Step::Next);
        let next = selected(&list).map(str::to_owned);
        list.search("zzz");

        assert_eq!(
            (first.as_deref(), next.as_deref(), selected(&list)),
            (Some("ab-one"), Some("ab-two"), None)
        );
    }

    #[test]
    fn a_step_from_a_card_the_search_hides_lands_on_the_first_match() {
        let mut list = list(&["ab-one", "other", "ab-two"]);

        list.search("ab");
        list.point_at("other");
        list.select(Step::Next);

        assert_eq!(selected(&list), Some("ab-one"));
    }

    #[test]
    fn a_search_reads_the_title_ticket_repo_branch_and_pr_numbers() {
        let claimed = Card {
            claims: vec![Claim {
                repo: "gizmo".to_owned(),
                branch: Some("topic/left-rail".to_owned()),
                pr: Some(41),
                stack: vec![40, 41],
                ci: None,
                failing: Vec::new(),
                jobs: None,
                job_list: Vec::new(),
            }],
            face: Face {
                title: Some("Sidebar search".to_owned()),
                item: Some("ENG-7".to_owned()),
                ..Face::default()
            },
            ..card("scratch")
        };
        let mut list = Workspaces::new(vec![claimed, card("zzz")]);

        for typed in [
            "scratch",
            "sdbr",
            "eng-7",
            "gizmo",
            "leftrail",
            "#40",
            "41 search",
        ] {
            list.search(typed);

            assert_eq!(listed(&list), ["scratch"], "{typed}");
        }
    }

    #[test]
    fn a_listing_shows_only_its_cards_and_panels() {
        let cases: [(Listing, &[&str], Option<&str>); 4] = [
            (Listing::All, &["a", "r", "b"], Some("r")),
            (Listing::Own, &["a", "b"], None),
            (Listing::Reviews, &["r"], Some("r")),
            (Listing::Nothing, &[], None),
        ];

        for (listing, names, focused) in cases {
            let mut list = mixed();
            list.open("r");
            list.set_listing(listing);

            assert_eq!(listed(&list), names, "{listing:?}");
            assert_eq!(list.focused_listed(), focused, "{listing:?}");
        }
    }

    #[test]
    fn turning_to_a_listing_focuses_the_tab_of_it_left_last() {
        let mut list = mixed();
        for name in ["b", "a", "r"] {
            list.open(name);
        }

        list.turn_to(Listing::Own);
        let own = list.focused().map(str::to_owned);
        list.turn_to(Listing::Reviews);

        assert_eq!((own.as_deref(), list.focused()), (Some("a"), Some("r")));
    }

    #[test]
    fn closing_a_tab_keeps_focus_on_its_kind() {
        let mut list = mixed();
        for name in ["a", "b", "r"] {
            list.open(name);
        }
        list.open("b");

        list.close("b");

        assert_eq!(list.focused(), Some("a"));
    }

    #[test]
    fn returning_to_a_listing_restores_the_tab_left_last() {
        let mut list = mixed();
        list.open("a");

        list.turn_to(Listing::Reviews);
        list.set_listing(Listing::Own);

        assert_eq!(list.focused(), Some("a"));
    }

    #[test]
    fn a_tab_focus_passed_to_counts_as_left_last() {
        let mut list = mixed();
        for name in ["b", "a", "r"] {
            list.open(name);
        }
        list.open("a");

        list.close("a");
        list.turn_to(Listing::Reviews);
        list.turn_to(Listing::Own);

        assert_eq!(list.focused(), Some("b"));
    }
}
