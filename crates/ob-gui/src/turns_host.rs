//! The turns pane as the shell holds it: the pane for one workspace, and what a read of its view does to it.
//!
//! No window type here. The shell hands a read of `turns/<ws>` to [`TurnsHost::apply`] when the change stream names it, gives the
//! pane its keys, and carries out the diff the pane asks for.

use ob_gui_api::{Key, KeyOutcome, Pane as _};
use ob_gui_views::{DiffTarget, FetchError, TurnsPane, ViewLine};

use crate::top_host::Prefetched;

/// The turns of one workspace.
pub(crate) struct TurnsHost {
    pane: TurnsPane,
}

impl TurnsHost {
    pub(crate) fn new(ws: &str) -> Self {
        Self {
            pane: TurnsPane::new(ws),
        }
    }

    /// Takes in a read of the turns. Returns whether to redraw.
    pub(crate) fn apply(&mut self, body: Result<String, FetchError>) -> bool {
        let fetch = Prefetched {
            path: self.pane.view_key().path(),
            body,
        };

        self.pane.refresh(&fetch)
    }

    /// Gives `key` to the pane; the diff it asked to see when the key opened a file.
    pub(crate) fn key(&mut self, key: &Key) -> (KeyOutcome, Option<DiffTarget>) {
        let outcome = self.pane.key(key);

        (outcome, self.pane.take_diff())
    }

    /// What to draw.
    pub(crate) fn lines(&mut self) -> Vec<ViewLine> {
        self.pane.view()
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;

    use super::*;

    const TURNS: &str = r#"{"ws":"ws1","turns":[{"at":1000,"endedAt":4500,"prompt":"first","files":[{"repo":"a","path":"y.rs","added":2,"deleted":0}]}]}"#;

    fn press(host: &mut TurnsHost, names: &[&str]) -> Option<DiffTarget> {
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
            ["> first  3.5s +2 -0"]
        );
        assert_eq!(host.apply(Ok(TURNS.to_owned())), false);
    }

    #[test]
    fn enter_on_a_file_asks_for_its_diff() {
        let mut host = TurnsHost::new("ws1");
        host.apply(Ok(TURNS.to_owned()));

        let target = press(&mut host, &["enter", "down", "down", "enter"]);

        assert_eq!(
            target,
            Some(DiffTarget {
                ws: "ws1".to_owned(),
                repo: "a".to_owned(),
                path: "y.rs".to_owned(),
                turn_at: 1000
            })
        );
    }
}
