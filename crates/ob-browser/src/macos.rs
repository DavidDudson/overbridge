//! macOS, driven with `osascript` and System Events (needs the Accessibility permission). Its script is one argument, never
//! built from a window class: macOS Chromium ignores `--class`, so the window is the browser process's first window.
//! Hiding minimises that window, so a Chromium window of the user's own stays where it is.

use crate::compositor::{Compositor, CompositorError, Runner, has_area};
use crate::geometry::Rect;

/// The process name System Events knows the browser by.
const BROWSER_PROCESS: &str = "Chromium";

/// A macOS session. The class and workspace are not used: one browser window is placed at a time, on the desktop it is on.
#[derive(Debug)]
pub struct Osascript<R> {
    runner: R,
}

impl<R: Runner> Osascript<R> {
    #[must_use]
    pub const fn new(runner: R) -> Self {
        Self { runner }
    }

    fn script(&mut self, body: &str) -> Result<(), CompositorError> {
        let script = format!(
            "tell application \"System Events\" to tell process \"{BROWSER_PROCESS}\"\n{body}\nend tell"
        );

        self.runner.run("osascript", &["-e".to_owned(), script])
    }
}

impl<R: Runner> Compositor for Osascript<R> {
    fn show(&mut self, _class: &str, _workspace: &str, rect: Rect) -> Result<(), CompositorError> {
        has_area(rect)?;

        self.script(&format!(
            "set value of attribute \"AXMinimized\" of window 1 to false\nset position of window 1 to {{{}, {}}}\nset size of window 1 to {{{}, {}}}\nset frontmost to true",
            rect.left, rect.top, rect.width, rect.height
        ))
    }

    fn hide(&mut self, _class: &str) -> Result<(), CompositorError> {
        self.script("set value of attribute \"AXMinimized\" of window 1 to true")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Calls = Rc<RefCell<Vec<(String, Vec<String>)>>>;

    struct Recorder(Calls);

    impl Runner for Recorder {
        fn run(&mut self, program: &str, args: &[String]) -> Result<(), CompositorError> {
            self.0
                .borrow_mut()
                .push((program.to_owned(), args.to_vec()));

            Ok(())
        }
    }

    fn osascript() -> (Osascript<Recorder>, Calls) {
        let calls = Calls::default();

        (Osascript::new(Recorder(Rc::clone(&calls))), calls)
    }

    #[test]
    fn show_restores_places_sizes_and_raises_it() {
        let (mut compositor, calls) = osascript();
        let rect = Rect {
            left: -20,
            top: 50,
            width: 500,
            height: 600,
        };

        compositor
            .show("overbridge-browser-ws1", "1", rect)
            .unwrap();

        assert_eq!(
            calls.borrow().as_slice(),
            [(
                "osascript".to_owned(),
                vec![
                    "-e".to_owned(),
                    "tell application \"System Events\" to tell process \"Chromium\"\nset value of attribute \"AXMinimized\" of window 1 to false\nset position of window 1 to {-20, 50}\nset size of window 1 to {500, 600}\nset frontmost to true\nend tell".to_owned()
                ]
            )]
        );
    }

    #[test]
    fn hide_minimises_the_window_and_an_empty_slot_runs_nothing() {
        let (mut compositor, calls) = osascript();

        compositor.hide("overbridge-browser-ws1").unwrap();
        assert_eq!(
            calls.borrow()[0].1[1].ends_with("AXMinimized\" of window 1 to true\nend tell"),
            true
        );

        let empty = Rect {
            left: 0,
            top: 0,
            width: 0,
            height: 10,
        };
        assert_eq!(
            compositor
                .show("overbridge-browser-ws1", "1", empty)
                .is_err(),
            true
        );
        assert_eq!(calls.borrow().len(), 1);
    }
}
