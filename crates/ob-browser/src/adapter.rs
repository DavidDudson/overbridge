//! The compositor adapter a session gets.

use crate::compositor::{Compositor, CompositorError, Hyprland};
use crate::detect::{Missing, Session};
use crate::geometry::Rect;
use crate::macos::Osascript;
use crate::runner::CommandRunner;
use crate::sway::Swaymsg;
use crate::xdotool::Xdotool;

/// One of the adapters, over the real runner.
#[derive(Debug)]
pub enum Adapter {
    Hyprland(Hyprland<CommandRunner>),
    Sway(Swaymsg<CommandRunner>),
    Xdotool(Xdotool<CommandRunner>),
    Osascript(Osascript<CommandRunner>),
}

impl Adapter {
    /// The adapter for `session`.
    ///
    /// # Errors
    /// [`Missing`] when no adapter places windows in that session.
    pub const fn for_session(session: Session, runner: CommandRunner) -> Result<Self, Missing> {
        match session {
            Session::Hyprland => Ok(Self::Hyprland(Hyprland::new(runner))),
            Session::Sway => Ok(Self::Sway(Swaymsg::sway(runner))),
            Session::I3 => Ok(Self::Sway(Swaymsg::i3(runner))),
            Session::X11 => Ok(Self::Xdotool(Xdotool::new(runner))),
            Session::MacOs => Ok(Self::Osascript(Osascript::new(runner))),
            Session::Unsupported(missing) => Err(missing),
        }
    }
}

impl Compositor for Adapter {
    fn show(&mut self, class: &str, workspace: &str, rect: Rect) -> Result<(), CompositorError> {
        match self {
            Self::Hyprland(adapter) => adapter.show(class, workspace, rect),
            Self::Sway(adapter) => adapter.show(class, workspace, rect),
            Self::Xdotool(adapter) => adapter.show(class, workspace, rect),
            Self::Osascript(adapter) => adapter.show(class, workspace, rect),
        }
    }

    fn hide(&mut self, class: &str) -> Result<(), CompositorError> {
        match self {
            Self::Hyprland(adapter) => adapter.hide(class),
            Self::Sway(adapter) => adapter.hide(class),
            Self::Xdotool(adapter) => adapter.hide(class),
            Self::Osascript(adapter) => adapter.hide(class),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case::hyprland(Session::Hyprland, true)]
    #[case::sway(Session::Sway, true)]
    #[case::i3(Session::I3, true)]
    #[case::x11(Session::X11, true)]
    #[case::macos(Session::MacOs, true)]
    fn only_a_session_with_an_adapter_gets_one(#[case] session: Session, #[case] has: bool) {
        assert_eq!(
            Adapter::for_session(session, CommandRunner::default()).is_ok(),
            has
        );
    }

    #[test]
    fn a_session_without_an_adapter_says_why() {
        let error = Adapter::for_session(
            Session::Unsupported(Missing::Wayland),
            CommandRunner::default(),
        )
        .unwrap_err();

        assert_eq!(error, Missing::Wayland);
    }
}
