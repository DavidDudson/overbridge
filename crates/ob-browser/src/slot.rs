//! Who holds the diff pane's slot, the diff or the browser, and what backs the browser.
//!
//! A real window over the slot when the compositor can place one, else the screencast in the pane. Pure: the shell carries out the [`SlotAction`]s.

/// The shell binds it to a key and lists it in the palette.
pub const TOGGLE_COMMAND: &str = "browser.toggle";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occupant {
    Diff,
    Browser,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backing {
    /// No streaming cost.
    Window,
    Screencast,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotAction {
    /// The browser's window is hidden and its stream stopped.
    ShowDiff,
    ShowBrowser(Backing),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffSlot {
    occupant: Occupant,
    preferred: Backing,
    window_available: bool,
}

impl DiffSlot {
    /// Starts on the diff; the window is preferred when the compositor can place one.
    #[must_use]
    pub const fn new(window_available: bool) -> Self {
        Self {
            occupant: Occupant::Diff,
            preferred: Backing::Window,
            window_available,
        }
    }

    #[must_use]
    pub const fn occupant(&self) -> Occupant {
        self.occupant
    }

    /// Falls back to the screencast when the window is not available.
    #[must_use]
    pub const fn backing(&self) -> Backing {
        match (self.preferred, self.window_available) {
            (Backing::Window, true) => Backing::Window,
            _ => Backing::Screencast,
        }
    }

    pub const fn toggle(&mut self) -> SlotAction {
        match self.occupant {
            Occupant::Diff => {
                self.occupant = Occupant::Browser;

                SlotAction::ShowBrowser(self.backing())
            }
            Occupant::Browser => {
                self.occupant = Occupant::Diff;

                SlotAction::ShowDiff
            }
        }
    }

    /// While the browser is shown, the change is the shell's to carry out.
    pub fn prefer(&mut self, backing: Backing) -> Option<SlotAction> {
        let before = self.backing();

        self.preferred = backing;

        self.changed_from(before)
    }

    pub fn window_available(&mut self, available: bool) -> Option<SlotAction> {
        let before = self.backing();

        self.window_available = available;

        self.changed_from(before)
    }

    fn changed_from(self, before: Backing) -> Option<SlotAction> {
        let now = self.backing();

        match (self.occupant, now == before) {
            (Occupant::Browser, false) => Some(SlotAction::ShowBrowser(now)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_browser_takes_the_slot_with_a_window_when_one_can_be_placed_and_gives_it_back() {
        let mut slot = DiffSlot::new(true);

        assert_eq!(slot.toggle(), SlotAction::ShowBrowser(Backing::Window));
        assert_eq!(slot.occupant(), Occupant::Browser);
        assert_eq!(slot.toggle(), SlotAction::ShowDiff);
        assert_eq!(slot.occupant(), Occupant::Diff);
    }

    #[test]
    fn with_no_window_available_the_browser_is_the_screencast() {
        let mut slot = DiffSlot::new(false);

        assert_eq!(slot.toggle(), SlotAction::ShowBrowser(Backing::Screencast));
    }

    #[test]
    fn losing_the_window_while_shown_falls_back_and_getting_it_back_returns() {
        let mut slot = DiffSlot::new(true);

        slot.toggle();

        assert_eq!(
            slot.window_available(false),
            Some(SlotAction::ShowBrowser(Backing::Screencast))
        );
        assert_eq!(slot.window_available(false), None);
        assert_eq!(
            slot.window_available(true),
            Some(SlotAction::ShowBrowser(Backing::Window))
        );
    }

    #[test]
    fn a_backing_choice_swaps_in_place_only_while_the_browser_is_shown() {
        let mut slot = DiffSlot::new(true);

        assert_eq!(slot.prefer(Backing::Screencast), None);
        assert_eq!(slot.toggle(), SlotAction::ShowBrowser(Backing::Screencast));
        assert_eq!(
            slot.prefer(Backing::Window),
            Some(SlotAction::ShowBrowser(Backing::Window))
        );
        assert_eq!(slot.prefer(Backing::Window), None);
    }

    #[test]
    fn a_window_that_comes_back_while_the_diff_shows_changes_nothing_until_the_toggle() {
        let mut slot = DiffSlot::new(false);

        assert_eq!(slot.window_available(true), None);
        assert_eq!(slot.toggle(), SlotAction::ShowBrowser(Backing::Window));
    }
}
