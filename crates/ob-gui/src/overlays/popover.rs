//! Which hover popover shows. At most one in the window; a trigger opens it after a delay and
//! leaving it closes it, unless a press pinned it.

use crate::indicators::Kind;

/// What a popover hangs from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    Checks,
    Indicator(Kind),
    LocalChecks,
    Usage,
    /// The sidebar card of this workspace; its popover takes no pointer.
    Card(String),
    /// The CI mark of the PR at this URL; its popover takes no pointer.
    PrChecks(String),
}

impl Target {
    /// A header trigger stays in place when the shown workspace changes.
    const fn follows_workspace(&self) -> bool {
        !matches!(self, Self::Card(_) | Self::PrChecks(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delay {
    Open,
    /// The grace that lets the pointer cross into the panel.
    Close,
}

/// A one-shot wait the shell runs; a later input leaves it without effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Timer {
    pub(crate) delay: Delay,
    ticket: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Input {
    /// The pointer entered or left a trigger.
    Over(Target, bool),
    OverPanel(bool),
    Press(Target),
    PressedOutside,
    /// Escape, a screen change or a menu opening.
    Dismiss,
    /// The window shows another workspace.
    Switched,
    /// The trigger is no longer drawn, so it will not report a leave.
    Gone(Target),
    Elapsed(Timer),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Popovers {
    open: Option<Target>,
    pinned: bool,
    over: Option<Target>,
    over_panel: bool,
    ticket: u64,
}

impl Popovers {
    pub(crate) const fn open(&self) -> Option<&Target> {
        self.open.as_ref()
    }

    /// The trigger under the pointer.
    pub(crate) const fn over(&self) -> Option<&Target> {
        self.over.as_ref()
    }

    /// False once a later input has left the wait without effect.
    pub(crate) const fn awaits(&self, timer: Timer) -> bool {
        timer.ticket == self.ticket
    }

    /// The next state, and the wait to start.
    #[must_use]
    pub(crate) fn input(self, input: Input) -> (Self, Option<Timer>) {
        match input {
            Input::Over(target, true) => self.entered(target),
            Input::Over(target, false) => self.left(&target),
            Input::OverPanel(true) if self.open.is_some() => (
                Self {
                    over_panel: true,
                    ..self
                }
                .cancel(),
                None,
            ),
            Input::OverPanel(true) => (self, None),
            Input::OverPanel(false) => {
                let next = Self {
                    over_panel: false,
                    ..self
                };
                if next.open.is_none() || next.pinned || next.over == next.open {
                    (next, None)
                } else {
                    next.wait(Delay::Close)
                }
            }
            Input::Press(target) if self.pinned && self.open.as_ref() == Some(&target) => {
                (self.closed(), None)
            }
            Input::Press(target) => (
                Self {
                    open: Some(target),
                    pinned: true,
                    ..self
                }
                .cancel(),
                None,
            ),
            // a press on a trigger is `Press`'s
            Input::PressedOutside if self.over.is_some() => (self, None),
            Input::PressedOutside | Input::Dismiss => (self.closed(), None),
            Input::Switched => self.switched(),
            Input::Gone(target) => (self.gone(&target), None),
            Input::Elapsed(timer) => (self.elapsed(timer), None),
        }
    }

    /// Another target closes what shows at once.
    fn entered(self, target: Target) -> (Self, Option<Timer>) {
        let same = self.open.as_ref() == Some(&target);
        let next = Self {
            over: Some(target),
            ..self
        };
        if same {
            (next.cancel(), None)
        } else {
            next.closed().wait(Delay::Open)
        }
    }

    /// The leave of one trigger can arrive after the next is entered, and then says nothing.
    fn left(self, target: &Target) -> (Self, Option<Timer>) {
        if self.over.as_ref() != Some(target) {
            return (self, None);
        }
        let next = Self { over: None, ..self };
        let shown = next.open.is_some();
        if shown && !next.pinned && !next.over_panel {
            next.wait(Delay::Close)
        } else {
            (next.cancel(), None)
        }
    }

    fn switched(self) -> (Self, Option<Timer>) {
        let follows = |held: &Option<Target>| held.as_ref().is_some_and(Target::follows_workspace);
        let again = follows(&self.over);
        if !again && !follows(&self.open) {
            return (self, None);
        }
        let next = self.closed();
        if again {
            next.wait(Delay::Open)
        } else {
            (next, None)
        }
    }

    fn gone(self, target: &Target) -> Self {
        let open = self.open.as_ref() == Some(target);
        if !open && self.over.as_ref() != Some(target) {
            return self;
        }
        let over = self.over.clone().filter(|over| over != target);
        let next = Self { over, ..self };
        if open { next.closed() } else { next.cancel() }
    }

    fn elapsed(self, timer: Timer) -> Self {
        if !self.awaits(timer) {
            return self;
        }
        match timer.delay {
            Delay::Open => Self {
                open: self.over.clone(),
                ..self
            },
            Delay::Close => self.closed(),
        }
    }

    fn cancel(self) -> Self {
        Self {
            ticket: self.ticket.wrapping_add(1),
            ..self
        }
    }

    /// Nothing shows and no wait is left; the trigger under the pointer is still known.
    fn closed(self) -> Self {
        Self {
            open: None,
            pinned: false,
            over_panel: false,
            ..self
        }
        .cancel()
    }

    fn wait(self, delay: Delay) -> (Self, Option<Timer>) {
        let next = self.cancel();
        let ticket = next.ticket;

        (next, Some(Timer { delay, ticket }))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Input, Popovers, Target, Timer};
    use crate::indicators::Kind;

    const TASKS: Target = Target::Indicator(Kind::Tasks);

    enum Step {
        Do(Input),
        /// The last wait started runs out.
        Wait,
    }

    /// What shows after each step.
    fn shown(steps: impl IntoIterator<Item = Step>) -> Vec<Option<Target>> {
        steps
            .into_iter()
            .scan(
                (Popovers::default(), None::<Timer>),
                |(state, last), step| {
                    let input = match step {
                        Step::Do(input) => input,
                        Step::Wait => Input::Elapsed(last.expect("a wait was started")),
                    };
                    let (next, timer) = std::mem::take(state).input(input);
                    *state = next;
                    *last = timer.or(*last);

                    Some(state.open().cloned())
                },
            )
            .collect()
    }

    fn over(target: Target) -> Step {
        Step::Do(Input::Over(target, true))
    }

    fn off(target: Target) -> Step {
        Step::Do(Input::Over(target, false))
    }

    #[test]
    fn a_popover_opens_after_the_delay_and_closes_after_leaving() {
        use Target::Checks;

        assert_eq!(
            shown([over(Checks), Step::Wait, off(Checks), Step::Wait]),
            [None, Some(Checks), Some(Checks), None]
        );
    }

    #[test]
    fn leaving_before_the_delay_opens_nothing() {
        use Target::Checks;

        assert_eq!(
            shown([over(Checks), off(Checks), Step::Wait]),
            [None, None, None]
        );
    }

    #[test]
    fn another_target_closes_the_shown_popover_at_once() {
        use Target::Checks;

        assert_eq!(
            shown([
                over(Checks),
                Step::Wait,
                over(TASKS),
                off(Checks),
                Step::Wait
            ]),
            [None, Some(Checks), None, None, Some(TASKS)]
        );
    }

    #[test]
    fn the_pointer_can_cross_into_the_panel() {
        use Target::Checks;

        assert_eq!(
            shown([
                over(Checks),
                Step::Wait,
                off(Checks),
                Step::Do(Input::OverPanel(true)),
                Step::Wait,
                Step::Do(Input::OverPanel(false)),
                Step::Wait,
            ]),
            [
                None,
                Some(Checks),
                Some(Checks),
                Some(Checks),
                Some(Checks),
                Some(Checks),
                None
            ]
        );
    }

    #[test]
    fn a_press_pins_until_pressed_again_or_outside() {
        use Input::{Press, PressedOutside};
        use Target::Usage;

        assert_eq!(
            shown([
                over(Usage),
                Step::Do(Press(Usage)),
                off(Usage),
                Step::Do(PressedOutside),
                over(Usage),
                Step::Do(Press(Usage)),
                Step::Do(PressedOutside),
                Step::Do(Press(Usage)),
                Step::Wait,
            ]),
            [
                None,
                Some(Usage),
                Some(Usage),
                None,
                None,
                Some(Usage),
                Some(Usage),
                None,
                None
            ]
        );
    }

    #[test]
    fn dismissing_closes_a_pinned_popover_and_the_resting_pointer_does_not_reopen_it() {
        use Target::Checks;

        assert_eq!(
            shown([
                over(Checks),
                Step::Do(Input::Press(Checks)),
                Step::Do(Input::Dismiss),
                Step::Wait,
            ]),
            [None, Some(Checks), None, None]
        );
    }

    #[test]
    fn a_later_input_leaves_an_earlier_wait_unawaited() {
        let (state, first) = Popovers::default().input(Input::Over(TASKS, true));
        let (state, _) = state.input(Input::Over(TASKS, false));
        let (state, second) = state.input(Input::Over(TASKS, true));

        assert_eq!(
            [first, second].map(|timer| timer.map(|timer| state.awaits(timer))),
            [Some(false), Some(true)]
        );
    }

    #[test]
    fn a_trigger_that_is_no_longer_drawn_closes_and_is_forgotten() {
        use Target::Usage;

        assert_eq!(
            shown([
                over(Usage),
                Step::Do(Input::Press(Usage)),
                Step::Do(Input::Gone(Usage)),
                Step::Do(Input::Switched),
                over(TASKS),
                Step::Do(Input::Gone(TASKS)),
                Step::Wait,
            ]),
            [None, Some(Usage), None, None, None, None, None]
        );
    }

    #[test]
    fn a_switch_reopens_a_header_popover_under_the_pointer_and_keeps_a_card() {
        let card = Target::Card("w1".to_owned());

        assert_eq!(
            shown([
                over(Target::Usage),
                Step::Wait,
                Step::Do(Input::Switched),
                Step::Wait,
                over(card.clone()),
                Step::Wait,
                Step::Do(Input::Switched),
            ]),
            [
                None,
                Some(Target::Usage),
                None,
                Some(Target::Usage),
                None,
                Some(card.clone()),
                Some(card)
            ]
        );
    }
}
