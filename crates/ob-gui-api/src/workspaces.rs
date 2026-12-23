//! The workspace list and the tabs opened from it: pure state, no toolkit and no I/O.

use std::collections::BTreeMap;

/// What the agent in a workspace is doing, as a card shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Busy,
    Waiting,
    Idle,
    Done,
    Away,
}

impl Activity {
    /// The activity for an agent state name (`busy`, `bg`, `waiting`, `done`, `idle`, `empty`); any other name, `end` among them, is `Away`.
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name {
            "busy" | "bg" => Self::Busy,
            "waiting" => Self::Waiting,
            "done" => Self::Done,
            "idle" | "empty" => Self::Idle,
            _ => Self::Away,
        }
    }
}

/// A PR's check result, as the card shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ci {
    Passing,
    Failing,
    Pending,
}

impl Ci {
    /// The result for a rollup name (`success`, `failure`, `error`, `pending`, `expected`); `None` for any other.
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

/// One repo a workspace has claimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub repo: String,
    pub branch: Option<String>,
    pub pr: Option<u64>,
    pub ci: Option<Ci>,
}

/// The check-queue class of a workspace's claims.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Priority {
    pub name: String,
    pub icon: String,
}

/// How full the agent's context window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextUse {
    /// 0 through 100.
    pub pct: u64,
    pub compacted: bool,
}

/// Where the workspace is in its lifecycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// One state name per stage, in lifecycle order.
    pub cells: Vec<String>,
    /// The stage the workspace is at.
    pub current: String,
    pub mergeable: bool,
    pub closed: bool,
}

/// What a card says of its workspace beyond the claims; each part is absent when the server does not know it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Face {
    pub title: Option<String>,
    /// The work item's id.
    pub item: Option<String>,
    pub priority: Option<Priority>,
    pub context: Option<ContextUse>,
    /// The headline in words.
    pub detail: Option<String>,
    /// The question the workspace has waited longest on.
    pub ask: Option<String>,
    pub progress: Option<Progress>,
}

/// One workspace card of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub ws: String,
    pub activity: Activity,
    pub claims: Vec<Claim>,
    pub iceboxed: bool,
    pub blocked: bool,
    /// The sidebar group's key from the server, and when the wait began; none from a server that predates them.
    pub group: Option<String>,
    pub waiting_since: Option<u64>,
    pub face: Face,
    /// How many cards of this one's group a fold left out.
    pub folded: usize,
}

/// A move of the list selection; it stops at either end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
    First,
    Last,
}

/// The cards, the selected one, and the workspaces opened as tabs with the one in focus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspaces {
    /// What the list shows: `all` with the folded groups cut to their first card.
    cards: Vec<Card>,
    /// Every card, in the order the server's groups give.
    all: Vec<Card>,
    /// The folded groups: a group key to how many cards it had when folded.
    folds: BTreeMap<String, usize>,
    selected: usize,
    tabs: Vec<String>,
    focus: Option<String>,
    expanded: Option<String>,
}

impl Workspaces {
    #[must_use]
    pub fn new(cards: Vec<Card>) -> Self {
        Self {
            all: cards.clone(),
            cards,
            folds: BTreeMap::new(),
            selected: 0,
            tabs: Vec::new(),
            focus: None,
            expanded: None,
        }
    }

    #[must_use]
    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    #[must_use]
    pub fn selected(&self) -> Option<&Card> {
        self.cards.get(self.selected)
    }

    #[must_use]
    pub fn tabs(&self) -> &[String] {
        &self.tabs
    }

    #[must_use]
    pub fn focused(&self) -> Option<&str> {
        self.focus.as_deref()
    }

    /// Whether the card of `ws` is shown in full.
    #[must_use]
    pub fn is_expanded(&self, ws: &str) -> bool {
        self.expanded.as_deref() == Some(ws)
    }

    /// Shows the selected card in full, or folds it back when it already is.
    pub fn toggle_expand(&mut self) {
        let name = self.selected().map(|card| card.ws.clone());
        self.expanded = match (name, self.expanded.as_deref()) {
            (Some(name), Some(open)) if name == open => None,
            (name, _) => name,
        };
    }

    pub fn select(&mut self, step: Step) {
        self.expanded = None;
        let last = self.cards.len().saturating_sub(1);
        self.selected = match step {
            Step::Next => self.selected.saturating_add(1).min(last),
            Step::Previous => self.selected.saturating_sub(1),
            Step::First => 0,
            Step::Last => last,
        };
    }

    /// Swap in a fresh list. The selection stays on the same workspace when it is still there, else on the
    /// nearest row; tabs of workspaces that are gone close, and focus moves to the last tab if its own closed.
    pub fn replace(&mut self, cards: Vec<Card>) {
        let name = self.selected().map(|card| card.ws.clone());
        self.all = cards;
        self.show(name.as_deref());
        let kept = &self.cards;
        self.expanded
            .take_if(|open| !kept.iter().any(|card| &card.ws == open));
        let last = self.cards.len().saturating_sub(1);
        self.selected = name
            .and_then(|name| self.cards.iter().position(|card| card.ws == name))
            .unwrap_or_else(|| self.selected.min(last));
        let cards = &self.cards;
        self.tabs
            .retain(|tab| cards.iter().any(|card| &card.ws == tab));
        if self
            .focus
            .as_ref()
            .is_some_and(|name| !self.tabs.contains(name))
        {
            self.focus = self.tabs.last().cloned();
        }
    }

    /// Folds the selected card's group to its first card, or opens it again; the selected card stays in view.
    pub fn toggle_fold(&mut self) {
        let Some(card) = self.selected() else {
            return;
        };
        let (name, Some(group)) = (card.ws.clone(), card.group.clone()) else {
            return;
        };
        let count = self
            .all
            .iter()
            .filter(|other| other.group.as_deref() == Some(group.as_str()))
            .count();

        if self.folds.remove(&group).is_none() {
            self.folds.insert(group, count);
        }

        self.show(Some(&name));
        self.selected = self
            .cards
            .iter()
            .position(|card| card.ws == name)
            .unwrap_or(0);
    }

    /// Rebuilds the shown cards from `all`. A folded group that gained a card opens again and stays open.
    fn show(&mut self, keep: Option<&str>) {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();

        for group in self.all.iter().filter_map(|card| card.group.as_deref()) {
            let count = counts.entry(group).or_default();

            *count = count.saturating_add(1);
        }

        self.folds
            .retain(|group, was| counts.get(group.as_str()).is_none_or(|now| now <= was));

        let mut shown: Vec<Card> = Vec::with_capacity(self.all.len());
        let mut firsts: BTreeMap<&str, usize> = BTreeMap::new();

        for card in &self.all {
            let group = card.group.as_deref();
            let folded = group.is_some_and(|group| self.folds.contains_key(group));

            let hidden_under = group
                .and_then(|group| firsts.get(group).copied())
                .filter(|_| folded && keep != Some(card.ws.as_str()));

            if let Some(head) = hidden_under.and_then(|first| shown.get_mut(first)) {
                head.folded = head.folded.saturating_add(1);
                continue;
            }

            let _first = group.map(|group| *firsts.entry(group).or_insert(shown.len()));

            shown.push(Card {
                folded: 0,
                ..card.clone()
            });
        }

        self.cards = shown;
    }

    /// Open the selected workspace as a tab (once) and focus it; returns its name.
    pub fn open_selected(&mut self) -> Option<&str> {
        let name = self.selected()?.ws.clone();
        if !self.tabs.contains(&name) {
            self.tabs.push(name.clone());
        }
        self.focus = Some(name);
        self.focus.as_deref()
    }

    /// Close a tab; when it had focus, focus passes to the tab that followed it, else the last.
    pub fn close(&mut self, name: &str) {
        let Some(at) = self.tabs.iter().position(|tab| tab == name) else {
            return;
        };
        self.tabs.remove(at);
        if self.focus.as_deref() == Some(name) {
            self.focus = self.tabs.get(at).or_else(|| self.tabs.last()).cloned();
        }
    }

    /// The window title: the app name, with how many agents wait on the user when any do.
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

    /// Close the focused tab; focus passes as `close` says.
    pub fn close_focused(&mut self) {
        if let Some(name) = self.focus.clone() {
            self.close(&name);
        }
    }

    /// Select and open the next workspace after the selected one whose agent waits, wrapping and skipping
    /// iceboxed cards; returns its name, or `None` (nothing changes) when no card waits.
    pub fn open_next_waiting(&mut self) -> Option<&str> {
        let count = self.cards.len();
        let found = (1..=count).find_map(|offset| {
            let at = self.selected.saturating_add(offset).checked_rem(count)?;
            let card = self.cards.get(at)?;
            (card.activity == Activity::Waiting && !card.iceboxed).then_some(at)
        })?;
        self.selected = found;
        self.open_selected()
    }

    /// Focus the tab at `index` (0-based); an index past the last tab changes nothing.
    pub fn focus_tab(&mut self, index: usize) {
        if let Some(name) = self.tabs.get(index) {
            self.focus = Some(name.clone());
        }
    }

    /// Focus the next tab (or the previous), wrapping at the ends.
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
        self.focus = self.tabs.get(to).cloned();
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Activity, Card, Ci, Face, Step, Workspaces};

    fn card(ws: &str) -> Card {
        Card {
            ws: ws.to_owned(),
            activity: Activity::Idle,
            claims: Vec::new(),
            iceboxed: false,
            blocked: false,
            group: None,
            waiting_since: None,
            face: Face::default(),
            folded: 0,
        }
    }

    fn list(names: &[&str]) -> Workspaces {
        Workspaces::new(names.iter().map(|name| card(name)).collect())
    }

    fn selected(list: &Workspaces) -> Option<&str> {
        list.selected().map(|card| card.ws.as_str())
    }

    fn in_group(ws: &str, group: &str) -> Card {
        Card {
            group: Some(group.to_owned()),
            ..card(ws)
        }
    }

    fn names(list: &Workspaces) -> Vec<&str> {
        list.cards().iter().map(|card| card.ws.as_str()).collect()
    }

    #[test]
    fn a_fold_keeps_the_first_card_and_the_selected_one_and_opens_when_the_group_grows() {
        let mut list = Workspaces::new(vec![
            in_group("a", "working"),
            in_group("b", "working"),
            in_group("c", "working"),
            in_group("z", "idle"),
        ]);

        list.select(Step::Next);
        list.select(Step::Next);
        list.toggle_fold();
        assert_eq!(names(&list), ["a", "c", "z"]);
        assert_eq!(selected(&list), Some("c"));
        assert_eq!(list.cards().first().map(|card| card.folded), Some(1));

        // moving the selection keeps the rows still until the next refresh
        list.select(Step::Last);
        assert_eq!(names(&list), ["a", "c", "z"]);

        // a refresh keeps the fold and the selection, and drops the card the selection left
        list.replace(vec![
            in_group("a", "working"),
            in_group("b", "working"),
            in_group("c", "working"),
            in_group("z", "idle"),
        ]);
        assert_eq!((names(&list), selected(&list)), (vec!["a", "z"], Some("z")));

        // a card joins the group: it opens again and stays open
        list.replace(vec![
            in_group("a", "working"),
            in_group("b", "working"),
            in_group("c", "working"),
            in_group("d", "working"),
            in_group("z", "idle"),
        ]);
        assert_eq!(names(&list), ["a", "b", "c", "d", "z"]);
        list.replace(vec![
            in_group("a", "working"),
            in_group("b", "working"),
            in_group("c", "working"),
            in_group("z", "idle"),
        ]);
        assert_eq!(names(&list), ["a", "b", "c", "z"]);

        // folding a card with no group does nothing
        let mut plain = list_of(&["x", "y"]);
        plain.toggle_fold();
        assert_eq!(names(&plain), ["x", "y"]);
    }

    fn list_of(names: &[&str]) -> Workspaces {
        list(names)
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
    fn space_expands_the_selected_card_until_it_is_toggled_moved_or_gone() {
        let mut list = list(&["a", "b"]);
        list.toggle_expand();
        assert_eq!(
            (list.is_expanded("a"), list.is_expanded("b")),
            (true, false)
        );
        list.replace(vec![card("b"), card("a")]);
        assert_eq!(list.is_expanded("a"), true);
        list.toggle_expand();
        assert_eq!(list.is_expanded("a"), false);
        list.toggle_expand();
        list.select(Step::Next);
        assert_eq!(list.is_expanded("a"), false);
        list.toggle_expand();
        list.replace(vec![card("a")]);
        assert_eq!(list.is_expanded("b"), false);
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

    #[test]
    fn a_tab_is_focused_by_its_position() {
        let mut list = list(&["a", "b", "c"]);
        for step in [Step::First, Step::Next, Step::Next] {
            list.select(step);
            list.open_selected();
        }
        for (index, expect) in [(0, "a"), (1, "b"), (9, "b"), (2, "c")] {
            list.focus_tab(index);
            assert_eq!(list.focused(), Some(expect), "{index}");
        }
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
}
