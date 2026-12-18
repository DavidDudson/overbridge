//! sway and i3, driven with `swaymsg` and `i3-msg`: one command line per call, windows chosen by a criteria prefix.

use crate::compositor::{Compositor, CompositorError, Runner, has_area, not_keyword, plain};
use crate::geometry::Rect;

/// What names a window: sway's `app_id` for a Wayland window, `class` for i3 and for a window under `XWayland`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Criterion {
    AppId,
    Class,
}

const SWAY_KEYS: &[Criterion] = &[Criterion::AppId, Criterion::Class];
const I3_KEYS: &[Criterion] = &[Criterion::Class];

/// sway or i3, through its `*-msg` program.
#[derive(Debug)]
pub struct Swaymsg<R> {
    runner: R,
    program: &'static str,
    criteria: &'static [Criterion],
}

impl<R: Runner> Swaymsg<R> {
    /// sway: `swaymsg`, windows matched by `app_id`, then by `class` for a browser running under `XWayland`.
    #[must_use]
    pub const fn sway(runner: R) -> Self {
        Self {
            runner,
            program: "swaymsg",
            criteria: SWAY_KEYS,
        }
    }

    /// i3: `i3-msg`, windows matched by `class`.
    #[must_use]
    pub const fn i3(runner: R) -> Self {
        Self {
            runner,
            program: "i3-msg",
            criteria: I3_KEYS,
        }
    }

    /// `[app_id="name"]`: the name is a regular expression in quotes, so a dot is escaped.
    fn criteria(class: &str, criterion: Criterion) -> Result<String, CompositorError> {
        if !plain(class) {
            return Err(CompositorError(format!("not a window class: {class}")));
        }
        let key = match criterion {
            Criterion::AppId => "app_id",
            Criterion::Class => "class",
        };

        Ok(format!("[{key}=\"^{}$\"]", class.replace('.', "\\.")))
    }

    /// Runs `line` with each criterion in turn and stops at the first the compositor accepts; no match is a refusal.
    fn command(&mut self, class: &str, line: &str) -> Result<(), CompositorError> {
        let mut last = CompositorError(format!("not a window class: {class}"));

        for criterion in self.criteria {
            let criteria = Self::criteria(class, *criterion)?;

            match self
                .runner
                .run(self.program, &[format!("{criteria} {line}")])
            {
                Ok(()) => return Ok(()),
                Err(error) => last = error,
            }
        }

        Err(last)
    }

    /// A workspace name in quotes, so "2: code" works; a quote, backslash, `;`, `,` or control character could end the command.
    fn workspace(name: &str) -> Result<String, CompositorError> {
        let bad = |part: char| part.is_control() || matches!(part, '"' | '\\' | ';' | ',');

        if name.is_empty() || !not_keyword(name) || name.chars().any(bad) {
            Err(CompositorError(format!("not a workspace: {name}")))
        } else {
            Ok(format!("\"{name}\""))
        }
    }
}

impl<R: Runner> Compositor for Swaymsg<R> {
    fn show(&mut self, class: &str, workspace: &str, rect: Rect) -> Result<(), CompositorError> {
        has_area(rect)?;
        let workspace = Self::workspace(workspace)?;

        self.command(
            class,
            &format!(
                "move to workspace {workspace}, floating enable, resize set {} px {} px, move absolute position {} px {} px",
                rect.width, rect.height, rect.left, rect.top
            ),
        )
    }

    fn hide(&mut self, class: &str) -> Result<(), CompositorError> {
        self.command(class, "move scratchpad")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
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

    const RECT: Rect = Rect {
        left: 600,
        top: 50,
        width: 500,
        height: 600,
    };

    fn calls_of(build: fn(Recorder) -> Swaymsg<Recorder>) -> (Swaymsg<Recorder>, Calls) {
        let calls = Calls::default();

        (build(Recorder(Rc::clone(&calls))), calls)
    }

    #[rstest]
    #[case::sway(Swaymsg::sway, "swaymsg", "app_id")]
    #[case::i3(Swaymsg::i3, "i3-msg", "class")]
    fn show_moves_floats_sizes_and_places_in_one_command(
        #[case] build: fn(Recorder) -> Swaymsg<Recorder>,
        #[case] program: &str,
        #[case] key: &str,
    ) {
        let (mut compositor, calls) = calls_of(build);

        compositor
            .show("overbridge-browser-a.b", "3", RECT)
            .unwrap();

        assert_eq!(
            calls.borrow().as_slice(),
            [(
                program.to_owned(),
                vec![format!(
                    "[{key}=\"^overbridge-browser-a\\.b$\"] move to workspace \"3\", floating enable, resize set 500 px 600 px, move absolute position 600 px 50 px"
                )]
            )]
        );
    }

    #[test]
    fn hide_sends_the_window_to_the_scratchpad() {
        let (mut compositor, calls) = calls_of(Swaymsg::sway);

        compositor.hide("overbridge-browser-ws1").unwrap();

        assert_eq!(
            calls.borrow()[0].1,
            ["[app_id=\"^overbridge-browser-ws1$\"] move scratchpad"]
        );
    }

    #[test]
    fn sway_falls_back_to_class_for_an_xwayland_window() {
        struct RefuseFirst(Calls);

        impl Runner for RefuseFirst {
            fn run(&mut self, program: &str, args: &[String]) -> Result<(), CompositorError> {
                self.0
                    .borrow_mut()
                    .push((program.to_owned(), args.to_vec()));

                let first = self.0.borrow().len() == 1;

                first
                    .then(|| CompositorError("No matching node".to_owned()))
                    .map_or(Ok(()), Err)
            }
        }

        let calls = Calls::default();
        let mut compositor = Swaymsg::sway(RefuseFirst(Rc::clone(&calls)));

        compositor.hide("ok").unwrap();

        let seen: Vec<String> = calls
            .borrow()
            .iter()
            .map(|call| call.1[0].clone())
            .collect();

        assert_eq!(
            seen,
            [
                "[app_id=\"^ok$\"] move scratchpad",
                "[class=\"^ok$\"] move scratchpad"
            ]
        );
    }

    #[test]
    fn a_workspace_named_with_a_space_is_quoted() {
        let (mut compositor, calls) = calls_of(Swaymsg::sway);

        compositor.show("ok", "2: code", RECT).unwrap();

        assert_eq!(
            calls.borrow()[0].1[0].contains("move to workspace \"2: code\","),
            true
        );
    }

    #[test]
    fn a_slot_with_no_area_runs_nothing() {
        let (mut compositor, calls) = calls_of(Swaymsg::sway);
        let flat = Rect { height: 0, ..RECT };

        assert_eq!(compositor.show("ok", "1", flat).is_err(), true);
        assert_eq!(calls.borrow().len(), 0);
    }

    #[rstest]
    #[case::quote("a\"b", "1")]
    #[case::semicolon("a;b", "1")]
    #[case::space("a b", "1")]
    #[case::empty("", "1")]
    #[case::bad_workspace("ok", "1, exec reboot")]
    #[case::keyword("ok", "next")]
    #[case::quote_in_workspace("ok", "a\"b")]
    fn a_name_that_could_end_the_command_runs_nothing(
        #[case] class: &str,
        #[case] workspace: &str,
    ) {
        let (mut compositor, calls) = calls_of(Swaymsg::sway);

        assert_eq!(compositor.show(class, workspace, RECT).is_err(), true);
        assert_eq!(calls.borrow().len(), 0);
    }
}
