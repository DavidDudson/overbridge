/// Allocated by the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(u32);

impl PaneId {
    #[must_use]
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// In the shell's units (logical pixels); origin top left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

/// Shares are per mille of the parent: the first child gets `share`, the second the rest.
const FULL_SHARE: u16 = 1000;

fn part(total: u32, share: u16) -> u32 {
    let scaled = u64::from(total)
        .saturating_mul(u64::from(share.min(FULL_SHARE)))
        .checked_div(u64::from(FULL_SHARE))
        .unwrap_or(0);
    u32::try_from(scaled).unwrap_or(total)
}

impl Rect {
    /// Exclusive.
    #[must_use]
    pub const fn right(&self) -> u32 {
        self.left.saturating_add(self.width)
    }

    /// Exclusive.
    #[must_use]
    pub const fn bottom(&self) -> u32 {
        self.top.saturating_add(self.height)
    }

    /// The two areas tile the rect; a share over 1000 is taken as 1000.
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

    /// `None` unless `other` lies in `direction` and shares rows or columns.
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
