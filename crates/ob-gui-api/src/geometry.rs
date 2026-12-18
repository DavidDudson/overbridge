/// Stable identity of one pane in a [`crate::Layout`]; the shell allocates them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(u32);

impl PaneId {
    /// Wraps the shell's counter value.
    #[must_use]
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// The raw counter value.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Which way a split lays out its two children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// First child on the left, second on the right.
    Horizontal,
    /// First child on top, second below.
    Vertical,
}

/// A way to move focus between panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Toward smaller x.
    Left,
    /// Toward larger x.
    Right,
    /// Toward smaller y.
    Up,
    /// Toward larger y.
    Down,
}

/// A pane's area in the shell's units (logical pixels); the origin is the top left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub left: u32,
    /// Top edge.
    pub top: u32,
    /// Extent along x.
    pub width: u32,
    /// Extent along y.
    pub height: u32,
}

/// Shares are per mille of the parent: a first child gets `share` and the second the rest.
const FULL_SHARE: u16 = 1000;

fn part(total: u32, share: u16) -> u32 {
    let scaled = u64::from(total)
        .saturating_mul(u64::from(share.min(FULL_SHARE)))
        .checked_div(u64::from(FULL_SHARE))
        .unwrap_or(0);
    u32::try_from(scaled).unwrap_or(total)
}

impl Rect {
    /// Right edge, exclusive.
    #[must_use]
    pub const fn right(&self) -> u32 {
        self.left.saturating_add(self.width)
    }

    /// Bottom edge, exclusive.
    #[must_use]
    pub const fn bottom(&self) -> u32 {
        self.top.saturating_add(self.height)
    }

    /// Splits into the first and second child areas; the two always tile the whole rect (a share over 1000 is
    /// taken as 1000).
    #[must_use]
    pub fn divide(self, axis: Axis, first_share: u16) -> (Self, Self) {
        match axis {
            Axis::Horizontal => {
                let left = part(self.width, first_share);
                let first = Self {
                    width: left,
                    ..self
                };
                let second = Self {
                    left: self.left.saturating_add(left),
                    width: self.width.saturating_sub(left),
                    ..self
                };
                (first, second)
            }
            Axis::Vertical => {
                let top = part(self.height, first_share);
                let first = Self {
                    height: top,
                    ..self
                };
                let second = Self {
                    top: self.top.saturating_add(top),
                    height: self.height.saturating_sub(top),
                    ..self
                };
                (first, second)
            }
        }
    }

    /// The empty space between this rect and `other` when `other` lies in `direction` and shares rows or columns
    /// with it; `None` otherwise.
    #[must_use]
    pub const fn gap_toward(&self, other: &Self, direction: Direction) -> Option<u32> {
        let rows = self.top < other.bottom() && other.top < self.bottom();
        let columns = self.left < other.right() && other.left < self.right();
        match direction {
            Direction::Left if rows => self.left.checked_sub(other.right()),
            Direction::Right if rows => other.left.checked_sub(self.right()),
            Direction::Up if columns => self.top.checked_sub(other.bottom()),
            Direction::Down if columns => other.top.checked_sub(self.bottom()),
            Direction::Left | Direction::Right | Direction::Up | Direction::Down => None,
        }
    }
}
