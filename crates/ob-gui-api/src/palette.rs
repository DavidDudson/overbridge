use crate::keys::Action;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Action(Action),
    /// By its `<repo>/<id>` key.
    Button(String),
    /// By tab name (`@perf`).
    Tab(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub title: String,
    pub target: Target,
}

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
        Action::Sort => "Sort the list",
        Action::SortNext => "Next sort column",
        Action::SortPrev => "Previous sort column",
        Action::SortDir => "Reverse the sort",
        Action::NextTable => "Next table",
        Action::PrevTable => "Previous table",
        Action::View => "Compact or wide cards",
        Action::Source => "Focus on what needs you",
        Action::New => "New",
        Action::Open => "Open in the browser",
        Action::Silence => "Silence",
        Action::Delete => "Kill",
        Action::Freeze => "Freeze",
        Action::Refresh => "Refresh",
        Action::Expand => "Open folded block",
        Action::Fold => "Fold or open group",
        Action::Group => "Group by decorator",
        Action::Quit => "Quit",
        Action::Post => "Post",
        Action::Approve => "Approve",
        Action::Dismiss => "Remove workspace…",
        Action::Edit => "Open in editor",
        Action::Restart => "Restart the agent",
        Action::Item => "Open item link",
    }
}
