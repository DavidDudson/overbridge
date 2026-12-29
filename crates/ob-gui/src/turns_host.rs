//! No window types. The shell hands a `turns/<ws>` read to [`TurnsHost::apply`] when the change stream names it, gives the
//! pane its keys, and carries out the diff the pane asks for.

use std::ops::Range;

use ob_gui_api::{Key, KeyOutcome, Pane as _};
use ob_gui_views::{FetchError, Selected, TurnsIntent, TurnsPane, ViewLine};

use crate::top_host::Prefetched;

pub(crate) struct TurnsHost {
    pane: TurnsPane,
}

impl TurnsHost {
    pub(crate) fn new(ws: &str) -> Self {
        Self {
            pane: TurnsPane::new(ws),
        }
    }

    /// Returns whether to redraw.
    pub(crate) fn apply(&mut self, body: Result<String, FetchError>) -> bool {
        let fetch = Prefetched {
            path: self.pane.view_key().path(),
            body,
        };

        self.pane.refresh(&fetch)
    }

    pub(crate) fn key(&mut self, key: &Key) -> (KeyOutcome, Option<TurnsIntent>) {
        let outcome = self.pane.key(key);

        (outcome, self.pane.take_intent())
    }

    pub(crate) fn click(&mut self, line: usize) -> Option<TurnsIntent> {
        self.pane.click(line);
        self.pane.take_intent()
    }

    pub(crate) fn select(&mut self, at: u64) -> Selected {
        self.pane.select_turn(at)
    }

    pub(crate) fn lines(&self) -> Vec<ViewLine> {
        self.pane.lines()
    }

    pub(crate) fn lines_in(&self, range: Range<usize>) -> Vec<ViewLine> {
        self.pane.lines_in(range)
    }

    pub(crate) const fn line_count(&self) -> usize {
        self.pane.line_count()
    }

    pub(crate) fn selected_line(&self) -> Option<usize> {
        self.pane.selected_line()
    }

    pub(crate) fn has_turns(&self) -> bool {
        self.pane.has_turns()
    }

    pub(crate) fn summary(&self, open: bool) -> ViewLine {
        self.pane.summary(open)
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;

    use ob_gui_views::DiffTarget;

    use super::*;

    const TURNS: &str = r#"{"ws":"ws1","turns":[{"at":1000,"endedAt":4500,"prompt":"first","files":[{"repo":"a","path":"y.rs","added":2,"deleted":0}]}]}"#;

    fn press(host: &mut TurnsHost, names: &[&str]) -> Option<TurnsIntent> {
        names
            .iter()
            .filter_map(|name| {
                host.key(&Key {
                    name: (*name).to_owned(),
                    modifiers: Modifiers::NONE,
                })
                .1
            })
            .last()
    }

    #[test]
    fn a_read_fills_the_pane_and_an_unchanged_read_does_not_redraw() {
        let mut host = TurnsHost::new("ws1");

        assert!(host.apply(Ok(TURNS.to_owned())));
        assert_eq!(
            host.lines().iter().map(ViewLine::text).collect::<Vec<_>>(),
            [
                "  Prompt                                          Time Context Tools     Diff",
                "v first                                           3.5s       -     0  -  +2 -0",
                "    a +2 -0",
                "        y.rs +2 -0",
                "    No checks.",
            ]
        );
        assert_eq!(host.apply(Ok(TURNS.to_owned())), false);
    }

    #[test]
    fn enter_on_a_file_asks_for_its_diff() {
        let mut host = TurnsHost::new("ws1");
        host.apply(Ok(TURNS.to_owned()));

        let target = press(&mut host, &["down", "down", "enter"]);

        assert_eq!(
            target,
            Some(TurnsIntent::Diff(DiffTarget {
                ws: "ws1".to_owned(),
                repo: "a".to_owned(),
                path: "y.rs".to_owned(),
                turn_at: 1000
            }))
        );
    }
}
