//! The "Copied" hint: one at a time, gone once its newest copy has had its time.

#[derive(Debug, Default)]
pub(crate) struct Hint {
    latest: u64,
    shown: bool,
}

impl Hint {
    /// The ticket to [`Hint::expire`] this flash with.
    pub(crate) const fn flash(&mut self) -> u64 {
        self.latest = self.latest.wrapping_add(1);
        self.shown = true;
        self.latest
    }

    /// False when a later flash took over, so this one's time is moot.
    pub(crate) const fn expire(&mut self, ticket: u64) -> bool {
        let current = ticket == self.latest;
        if current {
            self.shown = false;
        }
        current
    }

    pub(crate) const fn shown(&self) -> bool {
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_later_copy_keeps_the_hint_up() {
        let mut hint = Hint::default();
        let first = hint.flash();
        let second = hint.flash();

        assert_eq!((hint.expire(first), hint.shown()), (false, true));
        assert_eq!((hint.expire(second), hint.shown()), (true, false));
    }
}
