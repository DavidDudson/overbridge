//! Putting the browser window over the diff slot and taking it away again, through the compositor.
//!
//! [`Compositor`] is the port; [`Hyprland`] is the first adapter (sway, i3 and X11 are beside it). It builds one `hyprctl --batch` line and hands it to a
//! [`Runner`], so the commands are tested without a compositor. Windows are found by their class (see
//! `launch::window_class`), never by title.

use crate::driver::Surface;
use crate::geometry::Rect;

/// A compositor refused or could not be asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct CompositorError(pub String);

/// What a compositor does for the browser.
pub trait Compositor {
    /// Float the window of `class` over `rect` on `workspace`, on top of its neighbours.
    ///
    /// # Errors
    /// The compositor could not be reached or refused a name.
    fn show(&mut self, class: &str, workspace: &str, rect: Rect) -> Result<(), CompositorError>;

    /// Move the window of `class` out of sight without closing it.
    ///
    /// # Errors
    /// The compositor could not be reached or refused a name.
    fn hide(&mut self, class: &str) -> Result<(), CompositorError>;
}

/// Runs a compositor's control program.
pub trait Runner {
    /// # Errors
    /// The program is missing, fails or runs past its limit.
    fn run(&mut self, program: &str, args: &[String]) -> Result<(), CompositorError>;
}

/// The workspace that holds a hidden browser window; nothing shows it.
const HIDDEN_WORKSPACE: &str = "special:overbridge-browser";

pub(crate) fn plain(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|part| part.is_ascii_alphanumeric() || matches!(part, '-' | '_' | '.'))
}

/// Workspace names a compositor reads as a direction or a toggle, not as a name.
const WORKSPACE_KEYWORDS: &[&str] = &[
    "next",
    "prev",
    "previous",
    "current",
    "back_and_forth",
    "empty",
    "number",
];

/// What `show` checks before it runs anything: a plain workspace name and a rectangle with some area.
pub(crate) fn placeable(workspace: &str, rect: Rect) -> Result<(), CompositorError> {
    if !plain(workspace) || !not_keyword(workspace) {
        return Err(CompositorError(format!("not a workspace: {workspace}")));
    }

    has_area(rect)
}

/// A slot a window can be put in: compositors refuse or ignore a zero size.
pub(crate) fn has_area(rect: Rect) -> Result<(), CompositorError> {
    if rect.width == 0 || rect.height == 0 {
        return Err(CompositorError("the slot has no area".to_owned()));
    }

    Ok(())
}

/// Whether `name` is not a compositor keyword.
pub(crate) fn not_keyword(name: &str) -> bool {
    !WORKSPACE_KEYWORDS.contains(&name)
}

/// The `hyprctl` window selector of a class: a regular expression, so a dot is escaped.
fn selector(class: &str) -> Result<String, CompositorError> {
    if plain(class) {
        Ok(format!("class:^({})$", class.replace('.', "\\.")))
    } else {
        Err(CompositorError(format!("not a window class: {class}")))
    }
}

/// How a Hyprland takes dispatches: Lua expressions from 0.55 on, the older text commands before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Syntax {
    Lua,
    Legacy,
}

/// One thing done to the browser's window; `window` is its `class:^(..)$` selector.
enum Step {
    Workspace(String),
    Float,
    Resize { width: u32, height: u32 },
    Place { left: i32, top: i32 },
    Raise,
}

impl Step {
    fn render(&self, syntax: Syntax, window: &str) -> String {
        match (syntax, self) {
            (Syntax::Lua, Self::Workspace(target)) => format!(
                "hl.dsp.window.move({{workspace='{target}',follow=false,window='{window}'}})"
            ),
            (Syntax::Lua, Self::Float) => {
                format!("hl.dsp.window.float({{action='enable',window='{window}'}})")
            }
            (Syntax::Lua, Self::Resize { width, height }) => format!(
                "hl.dsp.window.resize({{x={width},y={height},relative=false,window='{window}'}})"
            ),
            (Syntax::Lua, Self::Place { left, top }) => {
                format!("hl.dsp.window.move({{x={left},y={top},relative=false,window='{window}'}})")
            }
            (Syntax::Lua, Self::Raise) => {
                format!("hl.dsp.window.alter_zorder({{mode='top',window='{window}'}})")
            }
            (Syntax::Legacy, Self::Workspace(target)) => {
                format!("movetoworkspacesilent {target},{window}")
            }
            (Syntax::Legacy, Self::Float) => format!("setfloating {window}"),
            (Syntax::Legacy, Self::Resize { width, height }) => {
                format!("resizewindowpixel exact {width} {height},{window}")
            }
            (Syntax::Legacy, Self::Place { left, top }) => {
                format!("movewindowpixel exact {left} {top},{window}")
            }
            (Syntax::Legacy, Self::Raise) => format!("alterzorder top,{window}"),
        }
    }
}

/// Hyprland, driven with `hyprctl --batch`.
///
/// Hyprland 0.55 and later read each dispatch as a Lua expression and refuse the older text form, so a batch is tried as
/// Lua first and as text when that fails; the one that worked is kept for the next call. Hyprland answers `ok` for a
/// window that does not exist, so a refusal means the syntax, not a missing window.
#[derive(Debug)]
pub struct Hyprland<R> {
    runner: R,
    syntax: Option<Syntax>,
}

impl<R: Runner> Hyprland<R> {
    #[must_use]
    pub const fn new(runner: R) -> Self {
        Self {
            runner,
            syntax: None,
        }
    }

    fn batch(&mut self, window: &str, steps: &[Step]) -> Result<(), CompositorError> {
        let order = self
            .syntax
            .map_or_else(|| vec![Syntax::Lua, Syntax::Legacy], |known| vec![known]);
        let mut refusals: Vec<String> = Vec::new();

        for syntax in order {
            let line = steps
                .iter()
                .map(|step| format!("dispatch {}", step.render(syntax, window)))
                .collect::<Vec<_>>()
                .join(" ; ");

            match self.runner.run("hyprctl", &["--batch".to_owned(), line]) {
                Ok(()) => {
                    self.syntax = Some(syntax);

                    return Ok(());
                }
                Err(CompositorError(message)) if !refusals.contains(&message) => {
                    refusals.push(message);
                }
                Err(_) => {}
            }
        }

        self.syntax = None;

        Err(CompositorError(refusals.join("; ")))
    }
}

impl<R: Runner> Compositor for Hyprland<R> {
    fn show(&mut self, class: &str, workspace: &str, rect: Rect) -> Result<(), CompositorError> {
        let window = selector(class)?;

        placeable(workspace, rect)?;

        let target = if workspace.chars().all(|part| part.is_ascii_digit()) {
            workspace.to_owned()
        } else {
            format!("name:{workspace}")
        };

        self.batch(
            &window,
            &[
                Step::Workspace(target),
                Step::Float,
                Step::Resize {
                    width: rect.width,
                    height: rect.height,
                },
                Step::Place {
                    left: rect.left,
                    top: rect.top,
                },
                Step::Raise,
            ],
        )
    }

    fn hide(&mut self, class: &str) -> Result<(), CompositorError> {
        let window = selector(class)?;

        self.batch(&window, &[Step::Workspace(HIDDEN_WORKSPACE.to_owned())])
    }
}

/// The browser's [`Surface`] on a compositor: reveal floats the window over the slot, conceal hides it.
///
/// A failed call is kept for [`failure`](Self::failure) and the next call tries again.
#[derive(Debug)]
pub struct CompositorSurface<C> {
    compositor: C,
    class: String,
    workspace: String,
    rect: Rect,
    failure: Option<CompositorError>,
}

impl<C: Compositor> CompositorSurface<C> {
    #[must_use]
    pub const fn new(compositor: C, class: String, workspace: String, rect: Rect) -> Self {
        Self {
            compositor,
            class,
            workspace,
            rect,
            failure: None,
        }
    }

    /// Where the slot is now; it takes effect at the next reveal.
    pub const fn place(&mut self, rect: Rect) {
        self.rect = rect;
    }

    /// The error of the last reveal or conceal, if it failed.
    #[must_use]
    pub const fn failure(&self) -> Option<&CompositorError> {
        self.failure.as_ref()
    }
}

impl<C: Compositor> Surface for CompositorSurface<C> {
    fn reveal(&mut self) {
        self.failure = self
            .compositor
            .show(&self.class, &self.workspace, self.rect)
            .err();
    }

    fn conceal(&mut self) {
        self.failure = self.compositor.hide(&self.class).err();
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

    struct Recorder {
        calls: Calls,
        fail: bool,
    }

    impl Runner for Recorder {
        fn run(&mut self, program: &str, args: &[String]) -> Result<(), CompositorError> {
            self.calls
                .borrow_mut()
                .push((program.to_owned(), args.to_vec()));

            if self.fail {
                Err(CompositorError("hyprctl: no such file".to_owned()))
            } else {
                Ok(())
            }
        }
    }

    fn hyprland(fail: bool) -> (Hyprland<Recorder>, Calls) {
        let calls = Calls::default();

        (
            Hyprland::new(Recorder {
                calls: Rc::clone(&calls),
                fail,
            }),
            calls,
        )
    }

    const RECT: Rect = Rect {
        left: 600,
        top: 50,
        width: 500,
        height: 600,
    };

    const LUA_SHOW: &str = "dispatch hl.dsp.window.move({workspace='3',follow=false,window='class:^(overbridge-browser-ws1)$'}) ; \
         dispatch hl.dsp.window.float({action='enable',window='class:^(overbridge-browser-ws1)$'}) ; \
         dispatch hl.dsp.window.resize({x=500,y=600,relative=false,window='class:^(overbridge-browser-ws1)$'}) ; \
         dispatch hl.dsp.window.move({x=600,y=50,relative=false,window='class:^(overbridge-browser-ws1)$'}) ; \
         dispatch hl.dsp.window.alter_zorder({mode='top',window='class:^(overbridge-browser-ws1)$'})";
    const LEGACY_SHOW: &str = "dispatch movetoworkspacesilent 3,class:^(overbridge-browser-ws1)$ ; \
         dispatch setfloating class:^(overbridge-browser-ws1)$ ; \
         dispatch resizewindowpixel exact 500 600,class:^(overbridge-browser-ws1)$ ; \
         dispatch movewindowpixel exact 600 50,class:^(overbridge-browser-ws1)$ ; \
         dispatch alterzorder top,class:^(overbridge-browser-ws1)$";

    /// A runner that refuses a batch holding `refuse`, as a Hyprland of the other syntax does.
    struct Picky {
        calls: Calls,
        refuse: &'static str,
    }

    impl Runner for Picky {
        fn run(&mut self, program: &str, args: &[String]) -> Result<(), CompositorError> {
            self.calls
                .borrow_mut()
                .push((program.to_owned(), args.to_vec()));

            if args[1].contains(self.refuse) {
                Err(CompositorError("')' expected near 'class'".to_owned()))
            } else {
                Ok(())
            }
        }
    }

    fn lines(calls: &Calls) -> Vec<String> {
        calls
            .borrow()
            .iter()
            .map(|call| call.1[1].clone())
            .collect()
    }

    #[test]
    fn show_floats_sizes_moves_and_raises_the_window_in_one_lua_batch() {
        let (mut compositor, calls) = hyprland(false);

        compositor
            .show("overbridge-browser-ws1", "3", RECT)
            .unwrap();

        assert_eq!(lines(&calls), [LUA_SHOW]);
    }

    #[test]
    fn an_older_hyprland_gets_the_text_commands_and_the_choice_is_kept() {
        let calls = Calls::default();
        let mut compositor = Hyprland::new(Picky {
            calls: Rc::clone(&calls),
            refuse: "hl.dsp",
        });

        compositor
            .show("overbridge-browser-ws1", "3", RECT)
            .unwrap();
        compositor
            .show("overbridge-browser-ws1", "3", RECT)
            .unwrap();

        assert_eq!(lines(&calls), [LUA_SHOW, LEGACY_SHOW, LEGACY_SHOW]);
    }

    #[test]
    fn a_refusal_of_both_forms_is_reported_once() {
        let calls = Calls::default();
        let mut compositor = Hyprland::new(Picky {
            calls: Rc::clone(&calls),
            refuse: "dispatch",
        });

        let error = compositor
            .show("overbridge-browser-ws1", "3", RECT)
            .unwrap_err();

        assert_eq!(
            error,
            CompositorError("')' expected near 'class'".to_owned())
        );
        assert_eq!(calls.borrow().len(), 2);
    }

    #[test]
    fn hide_sends_the_window_to_the_workspace_nothing_shows() {
        let (mut compositor, calls) = hyprland(false);

        compositor.hide("overbridge-browser-a.b").unwrap();

        assert_eq!(
            lines(&calls),
            [
                "dispatch hl.dsp.window.move({workspace='special:overbridge-browser',follow=false,window='class:^(overbridge-browser-a\\.b)$'})"
            ]
        );
    }

    #[test]
    fn a_named_workspace_is_addressed_by_name() {
        let (mut compositor, calls) = hyprland(false);

        compositor.show("ok", "web", RECT).unwrap();

        assert_eq!(lines(&calls)[0].contains("workspace='name:web'"), true);
    }

    #[rstest]
    #[case::semicolon("a;b", "1")]
    #[case::space("a b", "1")]
    #[case::comma("a,b", "1")]
    #[case::empty("", "1")]
    #[case::bad_workspace("ok", "1 ; dispatch exit")]
    fn a_name_that_could_end_the_command_runs_nothing(
        #[case] class: &str,
        #[case] workspace: &str,
    ) {
        let (mut compositor, calls) = hyprland(false);

        assert_eq!(compositor.show(class, workspace, RECT).is_err(), true);
        assert_eq!(calls.borrow().len(), 0);
    }

    #[test]
    fn the_surface_reveals_at_the_placed_rectangle_and_keeps_a_failure() {
        let (compositor, calls) = hyprland(false);
        let mut surface = CompositorSurface::new(
            compositor,
            "overbridge-browser-ws1".to_owned(),
            "2".to_owned(),
            Rect::default(),
        );

        surface.place(RECT);
        surface.reveal();
        surface.conceal();

        assert_eq!(surface.failure(), None);
        assert_eq!(calls.borrow().len(), 2);
        assert_eq!(calls.borrow()[0].1[1].contains("x=500,y=600"), true);

        let (compositor, _calls) = hyprland(true);
        let mut failing = CompositorSurface::new(
            compositor,
            "overbridge-browser-ws1".to_owned(),
            "2".to_owned(),
            RECT,
        );

        failing.reveal();

        assert_eq!(
            failing.failure(),
            Some(&CompositorError("hyprctl: no such file".to_owned()))
        );
    }
}
