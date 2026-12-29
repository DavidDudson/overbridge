//! The browser or the artifacts given the room. What the window shows, never saved.

use ob_gui_api::{Key, Modifiers};

use crate::sides::{Content, Side, Sides};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Beside the agent.
    Normal,
    /// The agent is hidden.
    Cinema,
    /// Only the panel and a small bar.
    Full,
}

impl Mode {
    pub(crate) const ALL: [Self; 3] = [Self::Normal, Self::Cinema, Self::Full];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Cinema => "Cinema",
            Self::Full => "Full",
        }
    }

    /// Shift-C and Shift-F.
    pub(crate) fn of_key(key: &Key) -> Option<Self> {
        match key.name.as_str() {
            "c" if key.modifiers == Modifiers::SHIFT => Some(Self::Cinema),
            "f" if key.modifiers == Modifiers::SHIFT => Some(Self::Full),
            _ => None,
        }
    }
}

/// The content that has the room, in Cinema or Full.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Enlarged {
    pub(crate) content: Content,
    pub(crate) mode: Mode,
}

/// The mode `content` is in.
pub(crate) fn mode_of(held: Option<Enlarged>, content: Content) -> Mode {
    held.filter(|held| held.content == content)
        .map_or(Mode::Normal, |held| held.mode)
}

/// Asking for the mode `content` is in goes back to normal.
pub(crate) fn asked(held: Option<Enlarged>, content: Content, mode: Mode) -> Option<Enlarged> {
    (mode != Mode::Normal && mode_of(held, content) != mode).then_some(Enlarged { content, mode })
}

const fn enlarges(content: Content) -> bool {
    matches!(content, Content::Browser | Content::Artifacts)
}

/// What a mode key acts on among the drawn sides: the enlarged one, else the right one.
pub(crate) fn target(sides: Sides, drawn: &[Side], held: Option<Enlarged>) -> Option<Content> {
    let shown = || {
        drawn
            .iter()
            .rev()
            .map(|&side| sides.of(side))
            .filter(|&content| enlarges(content))
    };
    shown()
        .find(|&content| mode_of(held, content) != Mode::Normal)
        .or_else(|| shown().next())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const fn held(content: Content, mode: Mode) -> Enlarged {
        Enlarged { content, mode }
    }

    #[test]
    fn asking_for_a_mode_toggles_it_and_switches_between_the_two() {
        use Content::{Artifacts, Browser};
        use Mode::{Cinema, Full, Normal};
        let held = |content, mode| Some(held(content, mode));

        let cases = [
            (None, Browser, Cinema, held(Browser, Cinema)),
            (held(Browser, Cinema), Browser, Cinema, None),
            (held(Browser, Cinema), Browser, Full, held(Browser, Full)),
            (held(Browser, Full), Browser, Normal, None),
            (held(Browser, Full), Artifacts, Full, held(Artifacts, Full)),
        ];

        for (before, content, mode, after) in cases {
            assert_eq!(asked(before, content, mode), after, "{before:?} {mode:?}");
        }
    }

    #[test]
    fn a_mode_key_is_a_shifted_letter() {
        let cases = [
            ("c", Modifiers::SHIFT, Some(Mode::Cinema)),
            ("f", Modifiers::SHIFT, Some(Mode::Full)),
            ("c", Modifiers::NONE, None),
            ("f", Modifiers::CTRL, None),
        ];

        for (name, modifiers, expected) in cases {
            let key = Key {
                name: name.to_owned(),
                modifiers,
            };
            assert_eq!(Mode::of_key(&key), expected, "{name}");
        }
    }

    #[test]
    fn a_mode_key_acts_on_a_drawn_browser_or_artifacts_side() {
        use Content::{Artifacts, Browser, Claude, Diff};
        let sides = |left, right| {
            Sides::default()
                .picked(Side::Left, left)
                .picked(Side::Right, right)
        };
        let both = [Side::Left, Side::Right];

        let cases = [
            (sides(Claude, Browser), &both[..], None, Some(Browser)),
            (sides(Claude, Diff), &both[..], None, None),
            (sides(Claude, Artifacts), &both[..1], None, None),
            (sides(Browser, Artifacts), &both[..], None, Some(Artifacts)),
            (
                sides(Browser, Artifacts),
                &both[..],
                Some(held(Browser, Mode::Cinema)),
                Some(Browser),
            ),
        ];

        for (sides, drawn, held, expected) in cases {
            assert_eq!(target(sides, drawn, held), expected, "{sides:?}");
        }
    }
}
