#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const NONE: Self = Self(0);
    pub const CTRL: Self = Self(1);
    pub const ALT: Self = Self(2);
    pub const SHIFT: Self = Self(4);
    /// Super, command or Windows key.
    pub const SUPER: Self = Self(8);

    #[must_use]
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// Named as the key table names keys (`"a"`, `"enter"`, `"f5"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// Lower case.
    pub name: String,
    pub modifiers: Modifiers,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KeyOutcome {
    /// The shell tries its own bindings.
    #[default]
    Ignored,
    Consumed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// Keep state and logic in toolkit-free types and build `View` only in [`Pane::view`]. A pane never polls: the shell calls it on input, focus, resize and new data.
pub trait Pane<View> {
    fn title(&self) -> String;

    fn focus_changed(&mut self, _focused: bool) {}

    fn key(&mut self, _key: &Key) -> KeyOutcome {
        KeyOutcome::Ignored
    }

    fn resized(&mut self, _size: Size) {}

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
