use std::fmt;
use std::mem::replace;

use crate::{Axis, Direction, PaneId, Rect};

const HALF: u16 = 500;
const MIN_SHARE: u16 = 100;
const MAX_SHARE: u16 = 900;
const FULL: u16 = 1000;

/// Why a layout change was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutError {
    /// The pane is not in the layout.
    UnknownPane(PaneId),
    /// The pane is already in the layout.
    DuplicatePane(PaneId),
    /// A layout always keeps one pane.
    LastPane,
}

impl fmt::Display for LayoutError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownPane(id) => write!(out, "pane {} is not in the layout", id.get()),
            Self::DuplicatePane(id) => write!(out, "pane {} is already in the layout", id.get()),
            Self::LastPane => write!(out, "the last pane cannot be closed"),
        }
    }
}

impl std::error::Error for LayoutError {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Leaf(PaneId),
    Split {
        axis: Axis,
        first_share: u16,
        first: Box<Self>,
        second: Box<Self>,
    },
}

impl Node {
    const fn is_leaf(&self, id: PaneId) -> bool {
        matches!(self, Self::Leaf(leaf) if leaf.get() == id.get())
    }

    fn contains(&self, id: PaneId) -> bool {
        match self {
            Self::Leaf(leaf) => *leaf == id,
            Self::Split { first, second, .. } => first.contains(id) || second.contains(id),
        }
    }

    fn split(&mut self, target: PaneId, axis: Axis, new: PaneId) -> bool {
        match self {
            Self::Leaf(leaf) if *leaf == target => {
                *self = Self::Split {
                    axis,
                    first_share: HALF,
                    first: Box::new(Self::Leaf(target)),
                    second: Box::new(Self::Leaf(new)),
                };
                true
            }
            Self::Leaf(_) => false,
            Self::Split { first, second, .. } => {
                first.split(target, axis, new) || second.split(target, axis, new)
            }
        }
    }

    fn collapse(&mut self, target: PaneId) -> bool {
        let Self::Split { first, second, .. } = &mut *self else {
            return false;
        };
        let sibling = if first.is_leaf(target) {
            second
        } else if second.is_leaf(target) {
            first
        } else {
            return false;
        };
        let kept = replace(&mut **sibling, Self::Leaf(target));
        *self = kept;
        true
    }

    fn close(&mut self, target: PaneId) -> bool {
        if self.collapse(target) {
            return true;
        }
        match self {
            Self::Leaf(_) => false,
            Self::Split { first, second, .. } => first.close(target) || second.close(target),
        }
    }

    fn set_share(&mut self, target: PaneId, share: u16) -> bool {
        let Self::Split {
            first_share,
            first,
            second,
            ..
        } = &mut *self
        else {
            return false;
        };
        if first.is_leaf(target) {
            *first_share = share;
            return true;
        }
        if second.is_leaf(target) {
            *first_share = FULL.saturating_sub(share);
            return true;
        }
        first.set_share(target, share) || second.set_share(target, share)
    }

    fn place(&self, area: Rect, out: &mut Vec<(PaneId, Rect)>) {
        match self {
            Self::Leaf(id) => out.push((*id, area)),
            Self::Split {
                axis,
                first_share,
                first,
                second,
            } => {
                let (first_area, second_area) = area.divide(*axis, *first_share);
                first.place(first_area, out);
                second.place(second_area, out);
            }
        }
    }
}

/// A tiling of panes: a binary tree of splits with one focused pane.
///
/// The tree holds ids only; the shell keeps the panes themselves. Every change keeps at least one pane and keeps
/// the focus on a pane that exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    root: Node,
    focused: PaneId,
}

impl Layout {
    /// A layout of one pane, focused.
    #[must_use]
    pub const fn new(first: PaneId) -> Self {
        Self {
            root: Node::Leaf(first),
            focused: first,
        }
    }

    /// Whether the pane is in the layout.
    #[must_use]
    pub fn contains(&self, id: PaneId) -> bool {
        self.root.contains(id)
    }

    /// The focused pane.
    #[must_use]
    pub const fn focused(&self) -> PaneId {
        self.focused
    }

    /// Every pane, left to right and top to bottom.
    #[must_use]
    pub fn panes(&self) -> Vec<PaneId> {
        self.rects(Rect {
            left: 0,
            top: 0,
            width: 0,
            height: 0,
        })
        .into_iter()
        .map(|(id, _)| id)
        .collect()
    }

    /// The area of every pane inside `area`, in pane order; the areas tile `area` exactly.
    #[must_use]
    pub fn rects(&self, area: Rect) -> Vec<(PaneId, Rect)> {
        let mut out = Vec::new();
        self.root.place(area, &mut out);
        out
    }

    /// Splits `target` in two along `axis`, putting `new` second; the focus stays where it was.
    ///
    /// # Errors
    /// `UnknownPane` when `target` is absent, `DuplicatePane` when `new` is already present.
    pub fn split(&mut self, target: PaneId, axis: Axis, new: PaneId) -> Result<(), LayoutError> {
        if self.contains(new) {
            return Err(LayoutError::DuplicatePane(new));
        }
        if self.root.split(target, axis, new) {
            Ok(())
        } else {
            Err(LayoutError::UnknownPane(target))
        }
    }

    /// Removes a pane; its sibling takes the space. Closing the focused pane moves focus to the pane that follows it in order, or the last pane.
    ///
    /// # Errors
    /// `UnknownPane` when absent, `LastPane` when it is the only one.
    pub fn close(&mut self, target: PaneId) -> Result<(), LayoutError> {
        let before = self.panes();
        let Some(index) = before.iter().position(|id| *id == target) else {
            return Err(LayoutError::UnknownPane(target));
        };
        if self.root.close(target) {
            if self.focused == target {
                let after = self.panes();
                self.focused = after
                    .get(index)
                    .or_else(|| after.last())
                    .copied()
                    .unwrap_or(self.focused);
            }
            Ok(())
        } else {
            Err(LayoutError::LastPane)
        }
    }

    /// Sets the share of its parent that `target` takes, in per mille, clamped to 100..=900 so no pane vanishes.
    ///
    /// # Errors
    /// `UnknownPane` when absent or when it has no parent split.
    pub fn set_share(&mut self, target: PaneId, share: u16) -> Result<(), LayoutError> {
        if self
            .root
            .set_share(target, share.clamp(MIN_SHARE, MAX_SHARE))
        {
            Ok(())
        } else {
            Err(LayoutError::UnknownPane(target))
        }
    }

    /// Focuses a pane.
    ///
    /// # Errors
    /// `UnknownPane` when absent.
    pub fn focus(&mut self, id: PaneId) -> Result<(), LayoutError> {
        if self.contains(id) {
            self.focused = id;
            Ok(())
        } else {
            Err(LayoutError::UnknownPane(id))
        }
    }

    /// Focuses the next pane in order, wrapping.
    pub fn focus_next(&mut self) {
        self.focused = self.neighbour_in_order(&self.panes(), self.focused, true);
    }

    /// Focuses the previous pane in order, wrapping.
    pub fn focus_previous(&mut self) {
        self.focused = self.neighbour_in_order(&self.panes(), self.focused, false);
    }

    /// Focuses the nearest pane in `direction` that shares rows or columns with the focused one inside `area`.
    /// Returns whether the focus moved.
    pub fn focus_toward(&mut self, direction: Direction, area: Rect) -> bool {
        let rects = self.rects(area);
        let Some(current) = rects
            .iter()
            .find(|(id, _)| *id == self.focused)
            .map(|(_, rect)| *rect)
        else {
            return false;
        };
        let nearest = rects
            .iter()
            .filter(|(id, _)| *id != self.focused)
            .filter_map(|(id, rect)| current.gap_toward(rect, direction).map(|gap| (gap, *id)))
            .min_by_key(|(gap, _)| *gap);
        nearest.map(|(_, id)| self.focused = id).is_some()
    }

    fn neighbour_in_order(&self, order: &[PaneId], from: PaneId, forward: bool) -> PaneId {
        let live: Vec<PaneId> = order
            .iter()
            .copied()
            .filter(|id| *id == from || self.contains(*id))
            .collect();
        let Some(position) = live.iter().position(|id| *id == from) else {
            return self.focused;
        };
        let count = live.len();
        let step = if forward {
            position.saturating_add(1)
        } else {
            position.saturating_add(count).saturating_sub(1)
        };
        live.get(step.checked_rem(count).unwrap_or(0))
            .copied()
            .unwrap_or(self.focused)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const AREA: Rect = Rect {
        left: 0,
        top: 0,
        width: 100,
        height: 50,
    };

    fn id(raw: u32) -> PaneId {
        PaneId::new(raw)
    }

    fn rect(left: u32, top: u32, width: u32, height: u32) -> Rect {
        Rect {
            left,
            top,
            width,
            height,
        }
    }

    /// A on the left; B top right; C bottom right.
    fn three() -> Layout {
        let mut layout = Layout::new(id(1));
        layout.split(id(1), Axis::Horizontal, id(2)).unwrap();
        layout.split(id(2), Axis::Vertical, id(3)).unwrap();
        layout
    }

    #[test]
    fn nested_splits_tile_the_area() {
        assert_eq!(
            three().rects(AREA),
            vec![
                (id(1), rect(0, 0, 50, 50)),
                (id(2), rect(50, 0, 50, 25)),
                (id(3), rect(50, 25, 50, 25))
            ]
        );
    }

    #[test]
    fn odd_sizes_leave_no_gap() {
        let layout = three();
        let rects = layout.rects(rect(0, 0, 101, 51));
        assert_eq!(rects.first().map(|entry| entry.1.right()), Some(50));
        assert_eq!(
            rects.get(1).map(|entry| (entry.1.width, entry.1.bottom())),
            Some((51, 25))
        );
        assert_eq!(rects.get(2).map(|entry| entry.1.bottom()), Some(51));
    }

    #[test]
    fn closing_gives_the_space_to_the_sibling_and_moves_focus() {
        let mut layout = three();
        layout.focus(id(3)).unwrap();
        layout.close(id(3)).unwrap();
        assert_eq!(
            layout.rects(AREA),
            vec![(id(1), rect(0, 0, 50, 50)), (id(2), rect(50, 0, 50, 50))]
        );
        assert_eq!(layout.focused(), id(2));
    }

    #[test]
    fn closing_the_first_pane_focuses_the_pane_that_follows() {
        let mut layout = three();
        layout.focus(id(1)).unwrap();
        layout.close(id(1)).unwrap();
        assert_eq!(layout.focused(), id(2));
    }

    #[test]
    fn an_oversized_share_still_tiles_the_rect() {
        let (first, second) = AREA.divide(Axis::Horizontal, 2000);
        assert_eq!((first, second), (rect(0, 0, 100, 50), rect(100, 0, 0, 50)));
    }

    #[test]
    fn a_collapsed_area_does_not_report_a_move() {
        let mut layout = three();
        assert!(!layout.focus_toward(Direction::Right, rect(0, 0, 0, 0)));
        assert_eq!(layout.focused(), id(1));
    }

    #[test]
    fn share_is_clamped_and_applies_to_the_named_pane() {
        let mut layout = three();
        layout.set_share(id(1), 0).unwrap();
        assert_eq!(
            layout.rects(AREA).first().map(|entry| entry.1.width),
            Some(10)
        );
        layout.set_share(id(1), 1000).unwrap();
        assert_eq!(
            layout.rects(AREA).first().map(|entry| entry.1.width),
            Some(90)
        );
        layout.set_share(id(3), 100).unwrap();
        assert_eq!(
            layout.rects(AREA).get(1).map(|entry| entry.1.height),
            Some(45)
        );
    }

    #[test]
    fn refused_changes_leave_the_layout_alone() {
        let mut layout = three();
        let before = layout.clone();
        assert_eq!(
            layout.split(id(1), Axis::Vertical, id(2)),
            Err(LayoutError::DuplicatePane(id(2)))
        );
        assert_eq!(
            layout.split(id(9), Axis::Vertical, id(4)),
            Err(LayoutError::UnknownPane(id(9)))
        );
        assert_eq!(layout.close(id(9)), Err(LayoutError::UnknownPane(id(9))));
        assert_eq!(layout.focus(id(9)), Err(LayoutError::UnknownPane(id(9))));
        assert_eq!(layout, before);
        assert_eq!(Layout::new(id(1)).close(id(1)), Err(LayoutError::LastPane));
    }

    #[test]
    fn focus_cycles_in_pane_order_and_wraps() {
        let mut layout = three();
        let mut seen = Vec::new();
        for _ in 0..4 {
            layout.focus_next();
            seen.push(layout.focused().get());
        }
        assert_eq!(seen, vec![2, 3, 1, 2]);
        layout.focus(id(1)).unwrap();
        layout.focus_previous();
        assert_eq!(layout.focused(), id(3));
    }

    #[test]
    fn focus_moves_to_the_adjacent_pane_only() {
        let mut layout = three();
        let cases = [
            (1, Direction::Right, true, 2),
            (3, Direction::Up, true, 2),
            (2, Direction::Down, true, 3),
            (3, Direction::Left, true, 1),
            (1, Direction::Left, false, 1),
            (1, Direction::Down, false, 1),
        ];
        for (start, direction, moved, end) in cases {
            layout.focus(id(start)).unwrap();
            assert_eq!(
                layout.focus_toward(direction, AREA),
                moved,
                "from {start} {direction:?}"
            );
            assert_eq!(layout.focused(), id(end), "from {start} {direction:?}");
        }
    }
}
