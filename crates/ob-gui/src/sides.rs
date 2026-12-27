//! What each side of the main split shows. One choice for every workspace.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Content {
    Claude,
    Diff,
    Browser,
    Shell,
    Editor,
}

impl Content {
    pub(crate) const ALL: [Self; 5] = [
        Self::Claude,
        Self::Diff,
        Self::Browser,
        Self::Shell,
        Self::Editor,
    ];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Diff => "Diff",
            Self::Browser => "Browser",
            Self::Shell => "Shell",
            Self::Editor => "Editor",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Sides {
    left: Content,
    right: Content,
}

impl Default for Sides {
    fn default() -> Self {
        Self {
            left: Content::Claude,
            right: Content::Diff,
        }
    }
}

impl Sides {
    pub(crate) const fn of(self, side: Side) -> Content {
        match side {
            Side::Left => self.left,
            Side::Right => self.right,
        }
    }

    pub(crate) fn side_of(self, content: Content) -> Option<Side> {
        [Side::Left, Side::Right]
            .into_iter()
            .find(|&side| self.of(side) == content)
    }

    pub(crate) fn shows(self, content: Content) -> bool {
        self.side_of(content).is_some()
    }

    /// Picking what the other side shows swaps the two.
    #[must_use]
    pub(crate) fn picked(self, side: Side, content: Content) -> Self {
        if self.of(side) == content {
            return self;
        }
        let (mine, other) = (self.of(side), content);
        let across = match side {
            Side::Left => self.right,
            Side::Right => self.left,
        };
        let kept = if across == other { mine } else { across };
        match side {
            Side::Left => Self {
                left: content,
                right: kept,
            },
            Side::Right => Self {
                left: kept,
                right: content,
            },
        }
    }

    /// The one side left beside a side panel: Claude's, else the one that is not the diff.
    pub(crate) fn beside_panel(self) -> Side {
        let not_diff = if self.left == Content::Diff {
            Side::Right
        } else {
            Side::Left
        };
        self.side_of(Content::Claude).unwrap_or(not_diff)
    }

    /// Where an editor opened from elsewhere is drawn.
    pub(crate) fn editor_host(self) -> Option<Side> {
        self.side_of(Content::Editor)
            .or_else(|| self.side_of(Content::Claude))
    }

    /// With nowhere to draw an editor, a side other than the diff's takes it.
    #[must_use]
    pub(crate) fn hosting_editor(self) -> Self {
        if self.editor_host().is_some() {
            return self;
        }
        self.picked(self.beside_panel(), Content::Editor)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::Content::{Browser, Claude, Diff, Editor, Shell};
    use super::*;

    const fn sides(left: Content, right: Content) -> Sides {
        Sides { left, right }
    }

    #[test]
    fn picking_the_other_sides_content_swaps_them() {
        let start = Sides::default();
        let cases = [
            (Side::Left, Diff, sides(Diff, Claude)),
            (Side::Right, Claude, sides(Diff, Claude)),
            (Side::Left, Shell, sides(Shell, Diff)),
            (Side::Right, Browser, sides(Claude, Browser)),
            (Side::Left, Claude, start),
        ];
        for (side, content, want) in cases {
            assert_eq!(start.picked(side, content), want, "{side:?} {content:?}");
        }
    }

    #[test]
    fn an_editor_takes_its_own_side_then_claudes_and_never_another() {
        let cases = [
            (sides(Claude, Editor), Some(Side::Right)),
            (sides(Diff, Claude), Some(Side::Right)),
            (sides(Diff, Shell), None),
        ];
        for (from, want) in cases {
            assert_eq!(from.editor_host(), want, "{from:?}");
        }
    }

    #[test]
    fn a_side_panel_keeps_claudes_side_else_one_without_the_diff() {
        let cases = [
            (sides(Claude, Diff), Side::Left),
            (sides(Shell, Claude), Side::Right),
            (sides(Diff, Shell), Side::Right),
            (sides(Shell, Diff), Side::Left),
        ];
        for (from, want) in cases {
            assert_eq!(from.beside_panel(), want, "{from:?}");
        }
    }

    #[test]
    fn a_side_other_than_the_diffs_makes_room_for_an_editor() {
        let cases = [
            (sides(Claude, Diff), sides(Claude, Diff)),
            (sides(Diff, Shell), sides(Diff, Editor)),
            (sides(Shell, Diff), sides(Editor, Diff)),
            (sides(Shell, Browser), sides(Editor, Browser)),
        ];
        for (from, want) in cases {
            assert_eq!(from.hosting_editor(), want, "{from:?}");
        }
    }
}
