use std::collections::HashSet;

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

#[derive(Debug, Default)]
pub(crate) struct DiffColumn {
    narrow: bool,
    pub(crate) px: f32,
    pub(crate) read: Option<String>,
    agent_seen: Option<String>,
    pub(crate) task: Option<gpui::Task<()>>,
    full: HashSet<String>,
    hidden: HashSet<String>,
    focused: Option<String>,
}

impl DiffColumn {
    pub(crate) fn fit(&mut self, column: Option<f32>) {
        self.narrow = column.is_none();
        self.px = column.unwrap_or_default();
    }

    pub(crate) const fn width(&self) -> Width {
        if self.narrow {
            Width::Narrow
        } else {
            Width::Wide
        }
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

    pub(crate) fn shown(&self, ws: &str, width: Width) -> Placement {
        if self.full.contains(ws) {
            Placement::Full
        } else if width == Width::Narrow || self.hidden.contains(ws) {
            Placement::Hidden
        } else {
            Placement::Column
        }
    }

    pub(crate) fn has_keyboard(&self, ws: &str, width: Width) -> bool {
        match self.shown(ws, width) {
            Placement::Full => true,
            Placement::Column => self.focused.as_deref() == Some(ws),
            Placement::Hidden => false,
        }
    }

    pub(crate) fn toggle(&mut self, ws: &str, width: Width) {
        match self.shown(ws, width) {
            Placement::Full => self.close_full(ws),
            Placement::Hidden if width == Width::Narrow => self.open_full(ws),
            Placement::Hidden => {
                self.hidden.remove(ws);
                self.focus(ws);
            }
            Placement::Column if self.has_keyboard(ws, width) => {
                self.hidden.insert(ws.to_owned());
                self.blur();
            }
            Placement::Column => self.focus(ws),
        }
    }

    pub(crate) fn open_full(&mut self, ws: &str) {
        self.full.insert(ws.to_owned());
    }

    pub(crate) fn close_full(&mut self, ws: &str) {
        self.full.remove(ws);
        self.blur();
    }

    pub(crate) fn focus(&mut self, ws: &str) {
        self.focused = Some(ws.to_owned());
    }

    pub(crate) fn blur(&mut self) {
        self.focused = None;
    }

    pub(crate) fn forget(&mut self, ws: &str) {
        self.close_full(ws);
        self.hidden.remove(ws);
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
    fn the_full_pane_returns_to_the_column_and_other_workspaces_keep_theirs() {
        let mut column = DiffColumn::default();
        column.focus("a");
        column.open_full("a");
        column.toggle("a", Width::Wide);

        let seen = ["a", "b"].map(|ws| {
            (
                column.shown(ws, Width::Wide),
                column.has_keyboard(ws, Width::Wide),
            )
        });

        assert_eq!(seen, [(Placement::Column, false); 2]);
    }
}
