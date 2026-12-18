/// Key modifiers as a bit set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers(u8);

impl Modifiers {
    /// No modifier.
    pub const NONE: Self = Self(0);
    /// Control.
    pub const CTRL: Self = Self(1);
    /// Alt or option.
    pub const ALT: Self = Self(2);
    /// Shift.
    pub const SHIFT: Self = Self(4);
    /// Super, command or the windows key.
    pub const SUPER: Self = Self(8);

    /// Both sets together.
    #[must_use]
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether every modifier of `other` is set.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// One key press, named the way the key table names keys (`"a"`, `"enter"`, `"f5"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// Key name, lower case.
    pub name: String,
    /// Modifiers held.
    pub modifiers: Modifiers,
}

/// What a pane did with a key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KeyOutcome {
    /// Not the pane's key: the shell tries its own bindings.
    #[default]
    Ignored,
    /// The pane used it.
    Consumed,
}

/// A pane's area in the shell's units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    /// Extent along x.
    pub width: u32,
    /// Extent along y.
    pub height: u32,
}

/// One pane of the shell: a terminal, a diff, a data view or the browser.
///
/// `View` is the toolkit's element type, chosen once by the shell. Panes keep state and logic in toolkit-free
/// types and build `View` only in [`Pane::view`], so a toolkit change rewrites those functions and nothing else.
/// A pane never polls: the shell calls it on input, focus, resize and when the pane reports new data.
pub trait Pane<View> {
    /// Tab and title-bar text.
    fn title(&self) -> String;

    /// The pane gained or lost focus.
    fn focus_changed(&mut self, _focused: bool) {}

    /// A key arrived while this pane has focus.
    fn key(&mut self, _key: &Key) -> KeyOutcome {
        KeyOutcome::Ignored
    }

    /// The pane's area changed.
    fn resized(&mut self, _size: Size) {}

    /// Builds what to draw for the current state.
    fn view(&mut self) -> View;
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    struct Echo {
        typed: String,
    }

    impl Pane<String> for Echo {
        fn title(&self) -> String {
            "echo".to_owned()
        }

        fn key(&mut self, key: &Key) -> KeyOutcome {
            if key.modifiers.contains(Modifiers::CTRL) {
                return KeyOutcome::Ignored;
            }
            self.typed.push_str(&key.name);
            KeyOutcome::Consumed
        }

        fn view(&mut self) -> String {
            self.typed.clone()
        }
    }

    #[test]
    fn a_pane_is_usable_behind_a_trait_object_and_defaults_are_inert() {
        let mut pane: Box<dyn Pane<String>> = Box::new(Echo {
            typed: String::new(),
        });
        let plain = Key {
            name: "a".to_owned(),
            modifiers: Modifiers::NONE,
        };
        let chord = Key {
            name: "q".to_owned(),
            modifiers: Modifiers::CTRL.with(Modifiers::SHIFT),
        };
        assert_eq!(pane.key(&plain), KeyOutcome::Consumed);
        assert_eq!(pane.key(&chord), KeyOutcome::Ignored);
        pane.focus_changed(true);
        pane.resized(Size {
            width: 1,
            height: 1,
        });
        assert_eq!(
            (pane.title(), pane.view()),
            ("echo".to_owned(), "a".to_owned())
        );
    }
}
