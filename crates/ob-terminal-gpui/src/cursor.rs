//! What the cursor looks like now: hollow without focus, and on or off while it blinks with it.

use std::time::Duration;

use ob_terminal::CursorShape;

/// How long the cursor stays on, and then off.
pub(crate) const HALF_PERIOD: Duration = Duration::from_millis(530);

/// None in the dark half of a blink.
pub(crate) const fn drawn(
    shape: CursorShape,
    focused: bool,
    blink: Option<Phase>,
) -> Option<CursorShape> {
    match (focused, blink) {
        (false, _) => Some(CursorShape::HollowBlock),
        (true, Some(Phase { lit: false, .. })) => None,
        (true, _) => Some(shape),
    }
}

/// One run of blinking. It starts lit and ends at the first tick with no paint since the one before, so a pane that is
/// hidden stops waking the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Phase {
    pub(crate) lit: bool,
    painted: bool,
}

impl Phase {
    pub(crate) const START: Self = Self {
        lit: true,
        painted: true,
    };

    pub(crate) const fn painted(self) -> Self {
        Self {
            painted: true,
            ..self
        }
    }

    /// None when the blink is over.
    pub(crate) fn ticked(self) -> Option<Self> {
        self.painted.then_some(Self {
            lit: !self.lit,
            painted: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn focus_shows_the_shape_and_its_loss_a_steady_hollow_block() {
        use CursorShape::{Beam, HollowBlock};

        let dark = Phase::START.ticked();
        let cases = [
            ((true, None), Some(Beam)),
            ((true, Some(Phase::START)), Some(Beam)),
            ((true, dark), None),
            ((false, None), Some(HollowBlock)),
            ((false, dark), Some(HollowBlock)),
        ];
        for ((focused, blink), want) in cases {
            assert_eq!(drawn(Beam, focused, blink), want, "{focused} {blink:?}");
        }
    }

    #[test]
    fn a_blink_alternates_while_painted_and_ends_when_not() {
        let dark = Phase::START.ticked().map(|phase| (phase.lit, phase));
        let Some((false, dark)) = dark else {
            panic!("the first tick goes dark: {dark:?}");
        };

        assert_eq!(dark.painted().ticked().map(|phase| phase.lit), Some(true));
        assert_eq!(dark.ticked(), None);
    }
}
