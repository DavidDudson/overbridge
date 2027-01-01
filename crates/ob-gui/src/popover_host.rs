//! The hover popovers' state: which one is open, and the screen and workspace it opened over.

use crate::overlays::popover::{Delay, Input, Popovers, Target, Timer};
use crate::screens::Screen;

/// The screen shown and the focused workspace.
type Place = (Screen, Option<String>);

#[derive(Debug, Default)]
pub(super) struct PopoverHost {
    popovers: Popovers,
    at: Option<Place>,
}

/// What an input asks of the window.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Fed {
    /// A wait to start.
    pub(super) timer: Option<Timer>,
    /// The open popover changed.
    pub(super) changed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Moved {
    Screen,
    Workspace,
}

impl PopoverHost {
    pub(super) const fn open(&self) -> Option<&Target> {
        self.popovers.open()
    }

    /// The triggers under the pointer and open.
    pub(super) fn held(&self) -> impl Iterator<Item = &Target> {
        [self.popovers.over(), self.popovers.open()]
            .into_iter()
            .flatten()
    }

    pub(super) fn input(&mut self, input: Input) -> Fed {
        let before = self.popovers.open().cloned();
        let (next, timer) = std::mem::take(&mut self.popovers).input(input);
        self.popovers = next;

        Fed {
            timer,
            changed: self.popovers.open() != before.as_ref(),
        }
    }

    /// What a finished wait feeds back.
    pub(super) fn elapsed(&self, timer: Timer, menu_shown: bool) -> Input {
        // a menu that a press opened outranks a pointer resting where it hangs
        let beneath = self.popovers.awaits(timer)
            && matches!(
                self.popovers.over(),
                Some(Target::Checks | Target::Indicator(_) | Target::LocalChecks)
            );
        if timer.delay == Delay::Open && beneath && menu_shown {
            Input::Dismiss
        } else {
            Input::Elapsed(timer)
        }
    }

    /// What changed since the last draw. None on the first.
    pub(super) fn moved(&mut self, now: Place) -> Option<Moved> {
        let before = self.at.replace(now)?;
        let after = self.at.as_ref()?;

        match (before.0 != after.0, before.1 != after.1) {
            (true, _) => Some(Moved::Screen),
            (false, true) => Some(Moved::Workspace),
            (false, false) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resting_pointer_yields_to_an_open_menu() {
        let mut host = PopoverHost::default();
        let fed = host.input(Input::Over(Target::Checks, true));
        let Some(timer) = fed.timer else {
            panic!("no open wait: {fed:?}");
        };

        assert_eq!(host.elapsed(timer, true), Input::Dismiss);
        assert_eq!(host.elapsed(timer, false), Input::Elapsed(timer));
    }

    #[test]
    fn a_press_changes_the_open_popover_without_a_wait() {
        let mut host = PopoverHost::default();

        assert_eq!(
            host.input(Input::Press(Target::Usage)),
            Fed {
                timer: None,
                changed: true
            }
        );
    }

    #[test]
    fn a_screen_change_outranks_a_workspace_switch() {
        let mut host = PopoverHost::default();
        let at = |screen, ws: &str| (screen, Some(ws.to_owned()));

        assert_eq!(host.moved(at(Screen::Fleet, "a")), None);
        assert_eq!(host.moved(at(Screen::Fleet, "b")), Some(Moved::Workspace));
        assert_eq!(host.moved(at(Screen::Reviews, "c")), Some(Moved::Screen));
        assert_eq!(host.moved(at(Screen::Reviews, "c")), None);
    }
}
