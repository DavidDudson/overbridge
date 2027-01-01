//! What each side of the main split shows. One choice for every workspace.

use ob_gui_api::control_ids::{
    ControlId, SPLIT_ARTIFACTS, SPLIT_BROWSER, SPLIT_CI, SPLIT_CLAUDE, SPLIT_DIFF, SPLIT_EDITOR,
    SPLIT_FEEDBACK, SPLIT_FINDINGS, SPLIT_INBOX, SPLIT_KEY_CHANGES, SPLIT_PLAN, SPLIT_PROPOSALS,
    SPLIT_REQUESTS, SPLIT_SHELL, SPLIT_TASKS, SPLIT_TURNS,
};
use serde::{Deserialize, Serialize};

use crate::lucide::Lucide;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Content {
    Claude,
    Diff,
    Browser,
    Shell,
    Editor,
    Turns,
    Artifacts,
    Findings,
    Inbox,
    Tasks,
    Feedback,
    KeyChanges,
    Ci,
    Requests,
    Proposals,
    Plan,
}

impl Content {
    pub(crate) const fn control(self) -> ControlId {
        match self {
            Self::Claude => SPLIT_CLAUDE,
            Self::Diff => SPLIT_DIFF,
            Self::Browser => SPLIT_BROWSER,
            Self::Shell => SPLIT_SHELL,
            Self::Editor => SPLIT_EDITOR,
            Self::Turns => SPLIT_TURNS,
            Self::Artifacts => SPLIT_ARTIFACTS,
            Self::Findings => SPLIT_FINDINGS,
            Self::Inbox => SPLIT_INBOX,
            Self::Tasks => SPLIT_TASKS,
            Self::Feedback => SPLIT_FEEDBACK,
            Self::KeyChanges => SPLIT_KEY_CHANGES,
            Self::Ci => SPLIT_CI,
            Self::Requests => SPLIT_REQUESTS,
            Self::Proposals => SPLIT_PROPOSALS,
            Self::Plan => SPLIT_PLAN,
        }
    }

    pub(crate) const ALL: [Self; 16] = [
        Self::Claude,
        Self::Diff,
        Self::Browser,
        Self::Shell,
        Self::Editor,
        Self::Turns,
        Self::Artifacts,
        Self::Findings,
        Self::Inbox,
        Self::Tasks,
        Self::Feedback,
        Self::KeyChanges,
        Self::Ci,
        Self::Requests,
        Self::Proposals,
        Self::Plan,
    ];

    /// Whether the artifacts reader draws it. One reader, so only one such content has a side.
    pub(crate) const fn reads(self) -> bool {
        matches!(self, Self::Artifacts | Self::Plan)
    }

    /// What shows for the content where there is no room to name it, one of its own each.
    pub(crate) const fn icon(self) -> Lucide {
        match self {
            Self::Claude => Lucide::Asterisk,
            Self::Diff => Lucide::FileDiff,
            Self::Browser => Lucide::Globe,
            Self::Shell => Lucide::Terminal,
            Self::Editor => Lucide::Pencil,
            Self::Turns => Lucide::History,
            Self::Artifacts => Lucide::Artifacts,
            Self::Findings => Lucide::Search,
            Self::Inbox => Lucide::Inbox,
            Self::Tasks => Lucide::ListChecks,
            Self::Feedback => Lucide::MessageSquare,
            Self::KeyChanges => Lucide::Target,
            Self::Ci => Lucide::Workflow,
            Self::Requests => Lucide::ShieldQuestion,
            Self::Proposals => Lucide::FileText,
            Self::Plan => Lucide::ClipboardList,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Diff => "Diff",
            Self::Browser => "Browser",
            Self::Shell => "Shell",
            Self::Editor => "Editor",
            Self::Turns => "Turns",
            Self::Artifacts => "Artifacts",
            Self::Findings => "Findings",
            Self::Inbox => "Inbox",
            Self::Tasks => "Tasks",
            Self::Feedback => "Feedback",
            Self::KeyChanges => "Key changes",
            Self::Ci => "CI",
            Self::Requests => "Requests",
            Self::Proposals => "Proposals",
            Self::Plan => "Plan",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
}

impl Side {
    pub(crate) const fn across(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Sides {
    left: Content,
    right: Content,
    /// What the tasks' side showed before them, to give back.
    #[serde(skip_serializing_if = "Option::is_none")]
    under: Option<Content>,
}

impl Default for Sides {
    fn default() -> Self {
        Self {
            left: Content::Claude,
            right: Content::Diff,
            under: None,
        }
    }
}

impl Sides {
    pub(crate) const fn of(self, side: Side) -> Content {
        match side {
            Side::Left => self.left,
            Side::Right => self.right,
        }
    }

    pub(crate) fn side_of(self, content: Content) -> Option<Side> {
        [Side::Left, Side::Right]
            .into_iter()
            .find(|&side| self.of(side) == content)
    }

    pub(crate) fn shows(self, content: Content) -> bool {
        self.side_of(content).is_some()
    }

    #[must_use]
    pub(crate) fn picked(self, side: Side, content: Content) -> Self {
        if self.of(side) == content {
            return self;
        }
        let (mine, other) = (self.of(side), content);
        let across = self.of(side.across());
        let taken = across == other || (across.reads() && other.reads());
        let kept = if taken { mine } else { across };
        let (left, right) = match side {
            Side::Left => (content, kept),
            Side::Right => (kept, content),
        };
        let under = if [left, right].contains(&Content::Tasks) {
            self.under_tasks(mine)
        } else {
            self.under.filter(|_| {
                matches!(
                    content,
                    Content::Artifacts
                        | Content::Plan
                        | Content::Browser
                        | Content::Ci
                        | Content::Inbox
                        | Content::Feedback
                        | Content::Requests
                        | Content::Proposals
                )
            })
        };
        Self { left, right, under }
    }

    /// What the tasks give back once they take `mine`'s side; what only covered them is not kept.
    fn under_tasks(self, mine: Content) -> Option<Content> {
        if self.shows(Content::Tasks) {
            return self.under;
        }
        self.under.or_else(|| {
            Some(mine).filter(|mine| {
                !matches!(
                    mine,
                    Content::Ci
                        | Content::Inbox
                        | Content::Feedback
                        | Content::Requests
                        | Content::Proposals
                )
            })
        })
    }

    /// The tasks' side goes back to what it showed before them.
    #[must_use]
    pub(crate) fn without_tasks(self) -> Self {
        self.side_of(Content::Tasks)
            .map_or(self, |side| self.picked(side, self.restored(self.under)))
    }

    /// The tasks take the side a running editor leaves.
    #[must_use]
    pub(crate) fn with_tasks_beside_editor(self) -> Self {
        self.side_of(Content::Editor)
            .filter(|_| !self.shows(Content::Tasks))
            .map_or_else(
                || self.with_tasks(),
                |host| self.picked(host.across(), Content::Tasks),
            )
    }

    /// What a side takes back when the content that replaced `before` closes, never what the other side shows.
    pub(crate) fn restored(self, before: Option<Content>) -> Content {
        before
            .into_iter()
            .chain([Content::Diff, Content::Claude])
            .find(|&content| {
                !self.shows(content)
                    && !(content.reads() && (self.left.reads() || self.right.reads()))
            })
            .unwrap_or(Content::Shell)
    }

    /// Claude's side, else the one that is not the diff.
    pub(crate) fn beside_panel(self) -> Side {
        let not_diff = if self.left == Content::Diff {
            Side::Right
        } else {
            Side::Left
        };
        self.side_of(Content::Claude).unwrap_or(not_diff)
    }

    /// The tasks take the side beside the agent, unless one shows them already.
    #[must_use]
    pub(crate) fn with_tasks(self) -> Self {
        if self.shows(Content::Tasks) {
            return self;
        }
        self.picked(self.beside_agent(), Content::Tasks)
    }

    /// The findings take the side across from the diff, which shows the code a row is about.
    #[must_use]
    pub(crate) fn with_feedback(self) -> Self {
        let based = if self.shows(Content::Diff) {
            self
        } else {
            self.picked(self.beside_agent(), Content::Diff)
        };
        let diff = based.side_of(Content::Diff).unwrap_or(Side::Right);
        based.picked(diff.across(), Content::Feedback)
    }

    /// The findings take the side a running editor leaves; a picked row then draws the diff over them.
    #[must_use]
    pub(crate) fn with_feedback_beside_editor(self) -> Self {
        self.editor_host().map_or_else(
            || self.with_feedback(),
            |host| self.picked(host.across(), Content::Feedback),
        )
    }

    /// The sides as they were `before` the findings, else only their side goes back.
    #[must_use]
    pub(crate) fn without_feedback(self, before: Option<Self>) -> Self {
        let Some(side) = self.side_of(Content::Feedback) else {
            return self;
        };
        match before {
            Some(before) if self == before.with_feedback() => before,
            Some(_) | None => self.picked(side, self.restored(before.map(|sides| sides.of(side)))),
        }
    }

    /// The turns take Claude's side or the one without the diff, which can then follow them.
    #[must_use]
    pub(crate) fn with_turns(self) -> Self {
        if self.shows(Content::Turns) {
            return self;
        }
        self.picked(self.beside_panel(), Content::Turns)
    }

    /// The turns take the side a running editor leaves; off their own side it draws on Claude's.
    #[must_use]
    pub(crate) fn with_turns_beside_editor(self) -> Self {
        let base = self
            .editor_host()
            .filter(|&host| self.of(host) == Content::Turns)
            .map_or(self, |host| self.picked(host, Content::Claude));
        base.editor_host().map_or_else(
            || base.with_turns(),
            |host| base.picked(host.across(), Content::Turns),
        )
    }

    /// The turns' side goes back to Claude, or to the diff while Claude is already shown.
    #[must_use]
    pub(crate) fn without_turns(self) -> Self {
        let back = if self.shows(Content::Claude) {
            Content::Diff
        } else {
            Content::Claude
        };
        self.side_of(Content::Turns)
            .map_or(self, |side| self.picked(side, back))
    }

    /// A diff asked for from the turns goes beside them.
    #[must_use]
    pub(crate) fn diff_beside_turns(self) -> Self {
        self.side_of(Content::Turns)
            .filter(|_| !self.shows(Content::Diff))
            .map_or(self, |side| self.picked(side.across(), Content::Diff))
    }

    /// Where a followed diff is drawn: the diff's side, else one that leaves the turns.
    pub(crate) fn peek_side(self) -> Side {
        self.side_of(Content::Diff).unwrap_or_else(|| {
            self.side_of(Content::Turns)
                .map_or(Side::Right, Side::across)
        })
    }

    /// The side a reading pane takes: not Claude's.
    pub(crate) fn beside_agent(self) -> Side {
        match self.side_of(Content::Claude) {
            Some(Side::Right) => Side::Left,
            Some(Side::Left) | None => Side::Right,
        }
    }

    /// Where an editor opened from elsewhere is drawn.
    pub(crate) fn editor_host(self) -> Option<Side> {
        self.side_of(Content::Editor)
            .or_else(|| self.side_of(Content::Claude))
            .or_else(|| self.side_of(Content::Turns))
    }

    /// With nowhere to draw an editor, a side other than the diff's takes it.
    #[must_use]
    pub(crate) fn hosting_editor(self) -> Self {
        if self.editor_host().is_some() {
            return self;
        }
        self.picked(self.beside_panel(), Content::Editor)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::Content::{Browser, Claude, Diff, Editor, Shell, Turns};
    use super::*;

    const fn sides(left: Content, right: Content) -> Sides {
        Sides {
            left,
            right,
            under: None,
        }
    }

    #[test]
    fn no_two_contents_share_an_icon() {
        let shared: Vec<(Content, Content)> = Content::ALL
            .iter()
            .enumerate()
            .flat_map(|(at, &one)| {
                Content::ALL[at + 1..]
                    .iter()
                    .map(move |&other| (one, other))
            })
            .filter(|(one, other)| one.icon() == other.icon())
            .collect();

        assert_eq!(shared, []);
    }

    #[test]
    fn the_tasks_give_their_side_back_to_what_it_showed() {
        let cases = [
            sides(Claude, Diff),
            sides(Claude, Shell),
            sides(Diff, Claude),
        ];
        for from in cases {
            let picked = from.picked(Side::Right, Content::Tasks);

            assert_eq!(picked.without_tasks(), from, "{from:?}");
            assert_eq!(from.with_tasks().without_tasks(), from, "{from:?}");
        }
    }

    #[test]
    fn the_findings_give_back_every_side_they_took() {
        for from in [
            sides(Claude, Diff),
            sides(Diff, Browser),
            sides(Claude, Browser),
        ] {
            let opened = from.with_feedback();

            assert_eq!(opened.without_feedback(Some(from)), from, "{from:?}");
        }
    }

    #[test]
    fn the_findings_leave_a_running_editor_on_screen() {
        let cases = [
            (sides(Claude, Diff), (Claude, Content::Feedback)),
            (sides(Diff, Editor), (Content::Feedback, Editor)),
        ];
        for (from, want) in cases {
            let to = from.with_feedback_beside_editor();

            assert_eq!((to.of(Side::Left), to.of(Side::Right)), want, "{from:?}");
            assert_eq!(to.without_feedback(Some(from)), from, "{from:?}");
        }
    }

    #[test]
    fn a_pane_over_the_tasks_keeps_what_they_covered() {
        for over in [
            Content::Artifacts,
            Content::Ci,
            Content::Inbox,
            Content::Requests,
            Content::Proposals,
        ] {
            let back = Sides::default()
                .with_tasks()
                .picked(Side::Right, over)
                .picked(Side::Right, Content::Tasks);

            assert_eq!(back.without_tasks(), Sides::default(), "{over:?}");
        }
    }

    #[test]
    fn tasks_leave_a_running_editor_on_screen() {
        let cases = [
            (sides(Claude, Editor), (Content::Tasks, Editor)),
            (sides(Claude, Diff), (Claude, Content::Tasks)),
        ];
        for (from, want) in cases {
            let to = from.with_tasks_beside_editor();

            assert_eq!((to.of(Side::Left), to.of(Side::Right)), want, "{from:?}");
        }
    }

    #[test]
    fn a_closed_side_never_takes_what_the_other_side_shows() {
        let shown = sides(Diff, Content::Artifacts);

        assert_eq!(
            [Some(Diff), Some(Shell), None].map(|before| shown.restored(before)),
            [Claude, Shell, Claude]
        );
        assert_eq!(shown.restored(Some(Content::Plan)), Claude);
    }

    #[test]
    fn picking_the_other_sides_content_swaps_them() {
        let start = Sides::default();
        let cases = [
            (Side::Left, Diff, sides(Diff, Claude)),
            (Side::Right, Claude, sides(Diff, Claude)),
            (Side::Left, Shell, sides(Shell, Diff)),
            (Side::Right, Browser, sides(Claude, Browser)),
            (Side::Left, Claude, start),
        ];
        for (side, content, want) in cases {
            assert_eq!(start.picked(side, content), want, "{side:?} {content:?}");
        }
    }

    #[test]
    fn the_plan_and_the_artifacts_never_share_the_screen() {
        use super::Content::{Artifacts, Plan};
        let cases = [
            (
                sides(Claude, Artifacts),
                Side::Left,
                Plan,
                sides(Plan, Claude),
            ),
            (
                sides(Claude, Artifacts),
                Side::Right,
                Plan,
                sides(Claude, Plan),
            ),
            (
                sides(Plan, Diff),
                Side::Right,
                Artifacts,
                sides(Diff, Artifacts),
            ),
        ];
        for (from, side, content, want) in cases {
            assert_eq!(from.picked(side, content), want, "{from:?} {side:?}");
        }
    }

    #[test]
    fn an_editor_takes_its_own_side_then_claudes_and_never_another() {
        let cases = [
            (sides(Claude, Editor), Some(Side::Right)),
            (sides(Diff, Claude), Some(Side::Right)),
            (sides(Diff, Shell), None),
            (sides(Diff, Turns), Some(Side::Right)),
        ];
        for (from, want) in cases {
            assert_eq!(from.editor_host(), want, "{from:?}");
        }
    }

    #[test]
    fn turns_take_the_side_beside_the_diff_and_give_it_back() {
        let cases = [
            (sides(Claude, Diff), sides(Turns, Diff), sides(Claude, Diff)),
            (sides(Diff, Claude), sides(Diff, Turns), sides(Diff, Claude)),
            (sides(Diff, Shell), sides(Diff, Turns), sides(Diff, Claude)),
            (
                sides(Claude, Turns),
                sides(Claude, Turns),
                sides(Claude, Diff),
            ),
        ];
        for (from, open, shut) in cases {
            assert_eq!(
                (from.with_turns(), from.with_turns().without_turns()),
                (open, shut),
                "{from:?}"
            );
        }
    }

    #[test]
    fn a_diff_asked_for_from_the_turns_goes_beside_them() {
        let cases = [
            (sides(Claude, Turns), sides(Diff, Turns), Side::Left),
            (sides(Turns, Claude), sides(Turns, Diff), Side::Right),
            (sides(Turns, Diff), sides(Turns, Diff), Side::Right),
            (sides(Claude, Shell), sides(Claude, Shell), Side::Right),
        ];
        for (from, asked, peek) in cases {
            assert_eq!(
                (
                    from.diff_beside_turns(),
                    from.diff_beside_turns().peek_side()
                ),
                (asked, peek),
                "{from:?}"
            );
        }
        assert_eq!(sides(Claude, Turns).peek_side(), Side::Left);
    }

    #[test]
    fn a_side_panel_keeps_claudes_side_else_one_without_the_diff() {
        let cases = [
            (sides(Claude, Diff), Side::Left),
            (sides(Shell, Claude), Side::Right),
            (sides(Diff, Shell), Side::Right),
            (sides(Shell, Diff), Side::Left),
        ];
        for (from, want) in cases {
            assert_eq!(from.beside_panel(), want, "{from:?}");
        }
    }

    #[test]
    fn a_reading_pane_never_takes_the_agents_side() {
        let cases = [
            (sides(Claude, Diff), Side::Right),
            (sides(Diff, Claude), Side::Left),
            (sides(Shell, Diff), Side::Right),
        ];
        for (from, want) in cases {
            assert_eq!(from.beside_agent(), want, "{from:?}");
        }
    }

    #[test]
    fn a_side_other_than_the_diffs_makes_room_for_an_editor() {
        let cases = [
            (sides(Claude, Diff), sides(Claude, Diff)),
            (sides(Diff, Shell), sides(Diff, Editor)),
            (sides(Shell, Diff), sides(Editor, Diff)),
            (sides(Shell, Browser), sides(Editor, Browser)),
            (sides(Turns, Diff), sides(Turns, Diff)),
        ];
        for (from, want) in cases {
            assert_eq!(from.hosting_editor(), want, "{from:?}");
        }
    }

    #[test]
    fn turns_leave_a_running_editor_on_screen() {
        let cases = [
            (sides(Claude, Diff), sides(Claude, Turns)),
            (sides(Turns, Diff), sides(Claude, Turns)),
            (sides(Diff, Editor), sides(Turns, Editor)),
            (sides(Claude, Turns), sides(Claude, Turns)),
        ];
        for (from, want) in cases {
            assert_eq!(from.with_turns_beside_editor(), want, "{from:?}");
        }
    }
}
