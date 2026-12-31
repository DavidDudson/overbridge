use std::collections::HashSet;

use crate::layout::{Shows, Split};
use crate::layout_file::{DiffLayout, Saved};
use crate::sides::{Content, Side, Sides};
use crate::view_mode::Enlarged;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Width {
    Wide,
    Narrow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placement {
    Hidden,
    Column,
    Full,
}

/// Whether the agent's header has room for its own buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum HeaderRoom {
    Roomy,
    #[default]
    Tight,
}

#[derive(Debug, Default)]
pub(crate) struct DiffColumn {
    narrow: bool,
    pub(crate) px: f32,
    pub(crate) split: Split,
    saved: Split,
    pub(crate) header: HeaderRoom,
    pub(crate) sides: Sides,
    /// The browser or artifacts in Cinema or Full.
    pub(crate) enlarged: Option<(String, Enlarged)>,
    /// The content a one-pane window draws in its terminal's place.
    pub(crate) single: Option<Content>,
    saved_single: Option<Content>,
    /// The layout picked for every diff pane.
    pub(crate) diff_layout: Option<DiffLayout>,
    /// The divider is being dragged.
    pub(crate) dragging: bool,
    pub(crate) read: Option<String>,
    agent_seen: Option<String>,
    task: Option<gpui::Task<()>>,
    loading: Option<String>,
    again: bool,
    full: HashSet<String>,
    focused: Option<String>,
    /// The layout write in flight, which the next one waits for.
    pub(crate) saving: Option<gpui::Task<()>>,
}

impl DiffColumn {
    pub(crate) fn new(saved: &Saved) -> Self {
        // an older layout's docked panel is on no side
        let sides = saved
            .single
            .filter(|&content| !saved.sides.shows(content))
            .map_or(saved.sides, |content| {
                if content == Content::Feedback {
                    saved.sides.with_feedback()
                } else {
                    saved.sides.picked(saved.sides.beside_agent(), content)
                }
            });
        Self {
            split: saved.split,
            saved: saved.split,
            sides,
            single: saved.single,
            saved_single: saved.single,
            diff_layout: saved.diff,
            ..Self::default()
        }
    }

    /// The diff follows a change of width only while it has the keyboard.
    pub(crate) fn fit(&mut self, column: Option<f32>) {
        match (self.narrow, column) {
            (true, Some(_)) => self.widen(),
            (false, None) => self.full.extend(self.focused.clone()),
            (true, None) | (false, Some(_)) => {}
        }
        self.narrow = column.is_none();
        self.px = column.unwrap_or_default();
        let single = self.single.filter(|_| !self.narrow);
        if let Some(side) = single.and_then(|content| self.sides.side_of(content)) {
            self.single = None;
            self.reveal(side);
        }
    }

    fn widen(&mut self) {
        self.full.clear();
        if self.focused.is_some() {
            self.keep_diff_in_split();
        }
    }

    fn keep_diff_in_split(&mut self) {
        self.reveal(self.sides.side_of(Content::Diff).unwrap_or(Side::Right));
    }

    pub(crate) const fn room(&mut self, roomy: bool) {
        self.header = if roomy {
            HeaderRoom::Roomy
        } else {
            HeaderRoom::Tight
        };
    }

    pub(crate) const fn width(&self) -> Width {
        if self.narrow {
            Width::Narrow
        } else {
            Width::Wide
        }
    }

    /// True once for each change still to be saved; a drag is saved when it ends.
    pub(crate) fn unsaved(&mut self) -> bool {
        let unsaved =
            !self.dragging && (self.split, self.single) != (self.saved, self.saved_single);
        if unsaved {
            (self.saved, self.saved_single) = (self.split, self.single);
        }
        unsaved
    }

    pub(crate) fn stale_after_turn(&self, ws: &str) -> bool {
        self.read.as_deref() == Some(ws)
    }

    pub(crate) fn stale_after_agent(&mut self, ws: &str, view: String) -> bool {
        let stale = self.stale_after_turn(ws) && self.agent_seen.as_ref() != Some(&view);
        if stale {
            self.agent_seen = Some(view);
        }
        stale
    }

    pub(crate) fn begin_load(&mut self, ws: &str) -> bool {
        self.again = self.loading.as_deref() == Some(ws);
        if self.again {
            return false;
        }
        self.loading = Some(ws.to_owned());
        true
    }

    pub(crate) fn loading(&self, ws: &str) -> bool {
        self.loading.as_deref() == Some(ws)
    }

    pub(crate) fn run(&mut self, task: gpui::Task<()>) {
        self.task = Some(task);
    }

    pub(crate) fn end_load(&mut self) -> bool {
        self.loading = None;
        std::mem::take(&mut self.again)
    }

    pub(crate) fn load_failed(&mut self, ws: &str) {
        if self.stale_after_turn(ws) {
            self.agent_seen = None;
        }
    }

    pub(crate) fn shown(&self, ws: &str, width: Width) -> Placement {
        if self.full.contains(ws) {
            Placement::Full
        } else if width == Width::Narrow || self.split.shows == Shows::Left {
            Placement::Hidden
        } else {
            Placement::Column
        }
    }

    pub(crate) fn has_keyboard(&self, ws: &str, width: Width) -> bool {
        let drawn = |side| self.split.shows.includes(side);
        match self.shown(ws, width) {
            Placement::Full => true,
            Placement::Column | Placement::Hidden => {
                width == Width::Wide
                    && self.focused.as_deref() == Some(ws)
                    && self.sides.side_of(Content::Diff).is_some_and(drawn)
            }
        }
    }

    pub(crate) fn toggle(&mut self, ws: &str, width: Width) {
        match self.shown(ws, width) {
            Placement::Full => self.close_full(ws),
            Placement::Hidden if width == Width::Narrow => self.fill(ws),
            Placement::Hidden => {
                self.split.shows = Shows::Both;
                self.focus(ws);
            }
            Placement::Column if self.has_keyboard(ws, width) => {
                self.split.shows = Shows::Left;
                self.blur();
            }
            Placement::Column => self.focus(ws),
        }
    }

    /// A window widened since the full pane was left gets the column back instead.
    pub(crate) fn open_full(&mut self, ws: &str) {
        if self.narrow {
            self.fill(ws);
        } else {
            self.keep_diff_in_split();
            self.focus(ws);
        }
    }

    fn fill(&mut self, ws: &str) {
        self.full.insert(ws.to_owned());
        self.focus(ws);
    }

    pub(crate) fn close_full(&mut self, ws: &str) {
        self.full.remove(ws);
        self.blur();
    }

    /// Drops the choices made for every workspace `listed` does not name.
    pub(crate) fn retain(&mut self, listed: impl Fn(&str) -> bool) {
        self.full.retain(|ws| listed(ws));
    }

    /// Makes `side` visible: shows a hidden split and drops another side a one-pane window drew.
    pub(crate) fn reveal(&mut self, side: Side) {
        let sides = self.sides;
        self.enlarged = self
            .enlarged
            .take()
            .filter(|(_, held)| sides.side_of(held.content) == Some(side));
        self.single = self
            .single
            .filter(|&content| sides.side_of(content) == Some(side));
        if !self.split.shows.includes(side) {
            self.split.shows = Shows::Both;
        }
    }

    pub(crate) fn focus(&mut self, ws: &str) {
        self.focused = Some(ws.to_owned());
    }

    pub(crate) fn blur(&mut self) {
        self.focused = None;
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn walk(width: Width, toggles: usize) -> Vec<(Placement, bool)> {
        let mut column = DiffColumn::default();
        let mut seen = vec![(column.shown("a", width), column.has_keyboard("a", width))];
        seen.extend((0..toggles).map(|_| {
            column.toggle("a", width);
            (column.shown("a", width), column.has_keyboard("a", width))
        }));
        seen
    }

    #[test]
    fn the_toggle_walks_the_column_and_the_full_pane() {
        use Placement::{Column, Full, Hidden};

        assert_eq!(
            walk(Width::Wide, 3),
            [
                (Column, false),
                (Column, true),
                (Hidden, false),
                (Column, true)
            ]
        );
        assert_eq!(
            walk(Width::Narrow, 2),
            [(Hidden, false), (Full, true), (Hidden, false)]
        );
    }

    #[test]
    fn only_a_new_agent_view_of_the_loaded_workspace_makes_the_column_stale() {
        let mut column = DiffColumn {
            read: Some("a".to_owned()),
            ..DiffColumn::default()
        };

        let stale = [("a", "1"), ("a", "1"), ("b", "2"), ("a", "2")]
            .map(|(ws, view)| column.stale_after_agent(ws, view.to_owned()));

        assert_eq!(stale, [true, false, false, true]);
    }

    #[test]
    fn a_read_during_a_load_asks_for_one_more_and_another_workspace_takes_over() {
        let mut column = DiffColumn::default();

        let started = ["a", "a", "a"].map(|ws| column.begin_load(ws));
        let again = [column.end_load(), column.end_load()];
        let switched = ["a", "b"].map(|ws| column.begin_load(ws));

        assert_eq!(
            (started, again, switched, column.end_load()),
            ([true, false, false], [true, false], [true, true], false)
        );
    }

    #[test]
    fn a_failed_load_is_retried_by_the_same_agent_view() {
        let mut column = DiffColumn {
            read: Some("a".to_owned()),
            ..DiffColumn::default()
        };
        column.stale_after_agent("a", "1".to_owned());

        column.load_failed("a");

        assert!(column.stale_after_agent("a", "1".to_owned()));
    }

    #[test]
    fn a_diff_follows_a_change_of_width_only_while_it_has_the_keyboard() {
        use Placement::{Column, Full, Hidden};

        type Step = fn(&mut DiffColumn);
        type Seen = [(Placement, bool); 2];
        let cases: [(&str, Step, Seen); 3] = [
            ("kept", |_| {}, [(Column, true), (Full, true)]),
            ("left", DiffColumn::blur, [(Column, false), (Hidden, false)]),
            (
                "hidden",
                |column| column.toggle("a", Width::Wide),
                [(Hidden, false), (Hidden, false)],
            ),
        ];
        for (case, step, expected) in cases {
            let mut column = DiffColumn::default();
            column.fit(None);
            column.toggle("a", Width::Narrow);
            let seen = |column: &DiffColumn| {
                (
                    column.shown("a", column.width()),
                    column.has_keyboard("a", column.width()),
                )
            };

            column.fit(Some(400.0));
            step(&mut column);
            let wide = seen(&column);
            column.fit(None);

            assert_eq!((case, [wide, seen(&column)]), (case, expected));
        }
    }

    fn picked(content: Content) -> DiffColumn {
        DiffColumn {
            sides: Sides::default().picked(Side::Right, content),
            single: Some(content),
            ..DiffColumn::default()
        }
    }

    #[test]
    fn an_older_layouts_docked_feedback_leaves_the_diff_on_screen() {
        let column = DiffColumn::new(&Saved {
            single: Some(Content::Feedback),
            ..Saved::default()
        });

        assert_eq!(
            [Content::Diff, Content::Feedback].map(|content| column.sides.side_of(content)),
            [Some(Side::Right), Some(Side::Left)]
        );
    }

    #[test]
    fn revealing_the_other_side_drops_what_a_one_pane_window_drew() {
        let kept = [Side::Left, Side::Right].map(|side| {
            let mut column = picked(Content::Tasks);
            column.reveal(side);
            column.single
        });

        assert_eq!(kept, [None, Some(Content::Tasks)]);
    }

    #[test]
    fn a_wide_window_reveals_the_side_a_one_pane_window_drew() {
        let kept = [None, Some(800.0)].map(|width| {
            let mut column = picked(Content::Ci);
            column.split.shows = Shows::Left;
            column.fit(width);
            (column.single, column.split.shows)
        });

        assert_eq!(
            kept,
            [(Some(Content::Ci), Shows::Left), (None, Shows::Both)]
        );
    }

    #[test]
    fn a_saved_pick_that_is_on_no_side_takes_the_one_beside_the_agent() {
        let column = DiffColumn::new(&Saved {
            single: Some(Content::Inbox),
            ..Saved::default()
        });

        assert_eq!(column.sides.side_of(Content::Inbox), Some(Side::Right));
    }

    #[test]
    fn the_full_pane_returns_to_the_column_and_other_workspaces_keep_theirs() {
        let mut column = DiffColumn::default();
        column.fit(None);
        column.open_full("a");
        column.toggle("a", Width::Narrow);

        let seen = ["a", "b"].map(|ws| {
            (
                column.shown(ws, Width::Wide),
                column.has_keyboard(ws, Width::Wide),
            )
        });

        assert_eq!(seen, [(Placement::Column, false); 2]);
    }
}
