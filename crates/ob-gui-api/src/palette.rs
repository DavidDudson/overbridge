//! The command palette: a typed query narrows a list of commands; pure state, no toolkit.

use crate::keys::Action;
use crate::workspaces::Step;

/// What choosing a command does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Run a key-table action in the focused pane.
    Action(Action),
    /// Press a configured top-panel button, by its `<repo>/<id>` key.
    Button(String),
    /// Open an orchestration tab, by its name (`@perf`).
    Tab(String),
}

/// One line of the palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub title: String,
    pub target: Target,
}

/// The palette: its commands, the query typed so far, the commands that match it and the highlighted one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    commands: Vec<Command>,
    query: String,
    matches: Vec<usize>,
    highlighted: usize,
}

/// How well `query` matches `title`: the lower the better, `None` when its letters do not appear in order.
/// A match that starts earlier and has fewer gaps ranks higher; case is ignored.
fn rank(title: &str, query: &str) -> Option<usize> {
    let mut wanted = query.chars().flat_map(char::to_lowercase).peekable();
    let mut first = None;
    let mut gaps = 0_usize;
    let mut last_hit = None;
    for (at, letter) in title.chars().flat_map(char::to_lowercase).enumerate() {
        let Some(next) = wanted.peek() else { break };
        if letter != *next {
            continue;
        }
        wanted.next();
        first.get_or_insert(at);
        if let Some(previous) = last_hit {
            gaps = gaps.saturating_add(at.saturating_sub(previous).saturating_sub(1));
        }
        last_hit = Some(at);
    }
    if wanted.peek().is_some() {
        return None;
    }
    Some(first.unwrap_or(0).saturating_mul(2).saturating_add(gaps))
}

impl Palette {
    /// A palette over `commands` with an empty query, which matches all of them in the order given.
    #[must_use]
    pub fn new(commands: Vec<Command>) -> Self {
        let matches = (0..commands.len()).collect();
        Self {
            commands,
            query: String::new(),
            matches,
            highlighted: 0,
        }
    }

    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The matching commands, best first; ties keep the order the commands were given in.
    pub fn matches(&self) -> impl Iterator<Item = &Command> {
        self.matches
            .iter()
            .filter_map(|index| self.commands.get(*index))
    }

    /// The index, among `matches`, of the highlighted command.
    #[must_use]
    pub const fn highlighted(&self) -> usize {
        self.highlighted
    }

    /// The highlighted command.
    #[must_use]
    pub fn chosen(&self) -> Option<&Command> {
        self.matches
            .get(self.highlighted)
            .and_then(|index| self.commands.get(*index))
    }

    /// Replace the query; the highlight goes back to the best match.
    pub fn set_query(&mut self, query: &str) {
        query.clone_into(&mut self.query);
        let mut ranked: Vec<(usize, usize)> = self
            .commands
            .iter()
            .enumerate()
            .filter_map(|(index, command)| Some((rank(&command.title, query)?, index)))
            .collect();
        ranked.sort_by_key(|(score, index)| (*score, *index));
        self.matches = ranked.into_iter().map(|(_, index)| index).collect();
        self.highlighted = 0;
    }

    /// Move the highlight; it stops at either end.
    pub fn highlight(&mut self, step: Step) {
        let last = self.matches.len().saturating_sub(1);
        self.highlighted = match step {
            Step::Next => self.highlighted.saturating_add(1).min(last),
            Step::Previous => self.highlighted.saturating_sub(1),
            Step::First => 0,
            Step::Last => last,
        };
    }
}

/// The palette's own commands for the actions of `keyset`, titled with the key a legend shows for each.
#[must_use]
pub fn action_commands(keyset: &[Action]) -> Vec<Command> {
    keyset
        .iter()
        .map(|action| Command {
            title: format!("{} ({})", title_of(*action), action.key()),
            target: Target::Action(*action),
        })
        .collect()
}

const fn title_of(action: Action) -> &'static str {
    match action {
        Action::Down => "Move down",
        Action::Up => "Move up",
        Action::Top => "Jump to the first row",
        Action::Bottom => "Jump to the last row",
        Action::Enter => "Open the selection",
        Action::In => "Go in",
        Action::Back => "Go back",
        Action::Filter => "Filter",
        Action::Sort => "Sort",
        Action::SortNext => "Next sort column",
        Action::SortPrev => "Previous sort column",
        Action::SortDir => "Reverse the sort",
        Action::NextTable => "Next table",
        Action::PrevTable => "Previous table",
        Action::View => "Change the view",
        Action::Source => "Change the source",
        Action::New => "New",
        Action::Open => "Open in the browser",
        Action::Silence => "Silence",
        Action::Delete => "Kill",
        Action::Freeze => "Freeze",
        Action::Refresh => "Refresh",
        Action::Expand => "Open folded block",
        Action::Fold => "Fold or open group",
        Action::Quit => "Quit",
        Action::Post => "Post",
        Action::Approve => "Approve",
        Action::Dismiss => "Dismiss",
        Action::Edit => "Open in editor",
        Action::Restart => "Restart agent",
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Command, Palette, Target, action_commands};
    use crate::keys::{Action, WORKSPACE_LIST};
    use crate::workspaces::Step;

    fn palette(titles: &[&str]) -> Palette {
        Palette::new(
            titles
                .iter()
                .map(|title| Command {
                    title: (*title).to_owned(),
                    target: Target::Button((*title).to_owned()),
                })
                .collect(),
        )
    }

    fn titles(palette: &Palette) -> Vec<&str> {
        palette
            .matches()
            .map(|command| command.title.as_str())
            .collect()
    }

    #[test]
    fn a_query_keeps_the_commands_whose_letters_appear_in_order_best_first() {
        let mut palette = palette(&[
            "Refresh",
            "Quit",
            "Open the selection",
            "Re-sort",
            "Reverse the sort",
        ]);
        let cases = [
            (
                "",
                vec![
                    "Refresh",
                    "Quit",
                    "Open the selection",
                    "Re-sort",
                    "Reverse the sort",
                ],
            ),
            ("re", vec!["Refresh", "Re-sort", "Reverse the sort"]),
            ("RS", vec!["Re-sort", "Refresh", "Reverse the sort"]),
            ("os", vec!["Open the selection"]),
            ("xyz", vec![]),
        ];
        for (query, expect) in cases {
            palette.set_query(query);
            assert_eq!(titles(&palette), expect, "query {query:?}");
        }
    }

    #[test]
    fn the_highlight_starts_on_the_best_match_and_stops_at_the_ends() {
        let mut palette = palette(&["Quit", "Refresh", "Reverse the sort"]);
        palette.set_query("re");
        assert_eq!(
            palette.chosen().map(|command| command.title.as_str()),
            Some("Refresh")
        );
        palette.highlight(Step::Last);
        palette.highlight(Step::Next);
        assert_eq!(
            palette.chosen().map(|command| command.title.as_str()),
            Some("Reverse the sort")
        );
        palette.highlight(Step::First);
        palette.highlight(Step::Previous);
        assert_eq!(
            palette.chosen().map(|command| command.title.as_str()),
            Some("Refresh")
        );
        palette.set_query("zzz");
        assert_eq!(palette.chosen(), None);
    }

    #[test]
    fn the_workspace_list_keyset_yields_one_titled_command_per_action() {
        let commands = action_commands(&WORKSPACE_LIST);
        let shown: Vec<_> = commands
            .iter()
            .map(|command| (command.title.as_str(), &command.target))
            .collect();
        assert_eq!(
            shown,
            [
                ("Move down (j)", &Target::Action(Action::Down)),
                ("Move up (k)", &Target::Action(Action::Up)),
                ("Jump to the first row (g)", &Target::Action(Action::Top)),
                ("Jump to the last row (G)", &Target::Action(Action::Bottom)),
                ("Open the selection (enter)", &Target::Action(Action::Enter)),
                ("New (n)", &Target::Action(Action::New)),
                ("Open in editor (e)", &Target::Action(Action::Edit)),
                ("Open in the browser (o)", &Target::Action(Action::Open)),
                ("Restart agent (R)", &Target::Action(Action::Restart)),
                ("Kill (d)", &Target::Action(Action::Delete)),
                ("Freeze (z)", &Target::Action(Action::Freeze)),
                ("Open folded block ( )", &Target::Action(Action::Expand)),
                ("Fold or open group (c)", &Target::Action(Action::Fold)),
                ("Quit (q)", &Target::Action(Action::Quit)),
            ]
        );
    }
}
