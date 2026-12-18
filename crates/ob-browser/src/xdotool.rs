//! X11, driven with `xdotool`. Its arguments are passed as an argument list, never through a shell.

use crate::compositor::{Compositor, CompositorError, Runner, placeable, plain};
use crate::geometry::Rect;

/// An X11 session. The workspace is not used: `xdotool` places the window on the desktop it is on.
#[derive(Debug)]
pub struct Xdotool<R> {
    runner: R,
}

impl<R: Runner> Xdotool<R> {
    #[must_use]
    pub const fn new(runner: R) -> Self {
        Self { runner }
    }

    fn window(class: &str) -> Result<String, CompositorError> {
        if plain(class) {
            Ok(format!("^{}$", class.replace('.', "\\.")))
        } else {
            Err(CompositorError(format!("not a window class: {class}")))
        }
    }

    fn command(&mut self, class: &str, steps: &[String]) -> Result<(), CompositorError> {
        let mut args = vec![
            "search".to_owned(),
            "--limit".to_owned(),
            "1".to_owned(),
            "--class".to_owned(),
            Self::window(class)?,
        ];

        args.extend_from_slice(steps);

        self.runner.run("xdotool", &args)
    }
}

impl<R: Runner> Compositor for Xdotool<R> {
    fn show(&mut self, class: &str, workspace: &str, rect: Rect) -> Result<(), CompositorError> {
        placeable(workspace, rect)?;

        self.command(
            class,
            &[
                "windowmap".to_owned(),
                "windowsize".to_owned(),
                rect.width.to_string(),
                rect.height.to_string(),
                "windowmove".to_owned(),
                "--".to_owned(),
                rect.left.to_string(),
                rect.top.to_string(),
                "windowraise".to_owned(),
            ],
        )
    }

    fn hide(&mut self, class: &str) -> Result<(), CompositorError> {
        self.command(class, &["windowunmap".to_owned()])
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

    fn xdotool() -> (Xdotool<Recorder>, Calls) {
        let calls = Calls::default();

        (Xdotool::new(Recorder(Rc::clone(&calls))), calls)
    }

    #[test]
    fn show_maps_sizes_moves_and_raises_the_window_found_by_class() {
        let (mut compositor, calls) = xdotool();
        let rect = Rect {
            left: -20,
            top: 50,
            width: 500,
            height: 600,
        };

        compositor
            .show("overbridge-browser-a.b", "1", rect)
            .unwrap();

        assert_eq!(
            calls.borrow().as_slice(),
            [(
                "xdotool".to_owned(),
                [
                    "search",
                    "--limit",
                    "1",
                    "--class",
                    "^overbridge-browser-a\\.b$",
                    "windowmap",
                    "windowsize",
                    "500",
                    "600",
                    "windowmove",
                    "--",
                    "-20",
                    "50",
                    "windowraise"
                ]
                .map(str::to_owned)
                .to_vec()
            )]
        );
    }

    #[test]
    fn hide_unmaps_and_a_bad_class_runs_nothing() {
        let (mut compositor, calls) = xdotool();

        compositor.hide("overbridge-browser-ws1").unwrap();
        assert_eq!(
            calls.borrow()[0].1.last().map(String::as_str),
            Some("windowunmap")
        );

        assert_eq!(compositor.hide("a b").is_err(), true);
        assert_eq!(calls.borrow().len(), 1);
    }
}
