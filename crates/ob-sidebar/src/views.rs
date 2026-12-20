//! Cycling the list's views: the sort, the group view and the card layout (`src/decorators.ts`, `src/sidebar-card.ts`).

use crate::sort::SidebarSort;

/// The sort after `mode`: the built-in modes, then one per decorator in `ids` (those that gave a sort), wrapping.
#[must_use]
pub fn next_sort(mode: &SidebarSort, ids: &[String]) -> SidebarSort {
    let order: Vec<SidebarSort> = [SidebarSort::Alpha, SidebarSort::Status, SidebarSort::Age]
        .into_iter()
        .chain(ids.iter().map(|id| SidebarSort::Decor(id.clone())))
        .collect();
    let at = order.iter().position(|each| each == mode);
    let next = at.map_or(0, |found| {
        found
            .saturating_add(1)
            .checked_rem(order.len())
            .unwrap_or(0)
    });

    order.get(next).cloned().unwrap_or(SidebarSort::Alpha)
}

/// The sort to keep after a gather: a decorator's sort stays while that decorator is still configured, else the first built-in mode.
#[must_use]
pub fn offered_sort(mode: &SidebarSort, configured: &[String]) -> SidebarSort {
    match mode {
        SidebarSort::Decor(id) if !configured.contains(id) => SidebarSort::Alpha,
        SidebarSort::Alpha | SidebarSort::Status | SidebarSort::Age | SidebarSort::Decor(_) => {
            mode.clone()
        }
    }
}

/// The group view after `current`: none (the lanes), then each decorator in `ids` (those that gave a group), wrapping.
#[must_use]
pub fn next_grouping(current: Option<&str>, ids: &[String]) -> Option<String> {
    let at = current.map_or(Some(0), |id| {
        ids.iter()
            .position(|each| each == id)
            .map(|found| found.saturating_add(1))
    });

    ids.get(at.unwrap_or(0)).cloned()
}

/// The group view to keep after a gather: while its decorator is configured; else the lanes.
#[must_use]
pub fn offered_grouping(current: Option<&str>, configured: &[String]) -> Option<String> {
    current
        .filter(|id| configured.iter().any(|each| each == id))
        .map(str::to_owned)
}

/// Narrower than this, `auto` draws compact cards.
const COMPACT_BELOW: usize = 36;

/// How the cards are drawn: one row each, or in full, or by the pane's width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Auto,
    Compact,
    Wide,
}

impl Layout {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "auto" => Some(Self::Auto),
            "compact" => Some(Self::Compact),
            "wide" => Some(Self::Wide),
            _ => None,
        }
    }

    /// Whether the cards draw as one row at `width` columns.
    #[must_use]
    pub const fn is_compact(self, width: usize) -> bool {
        matches!(self, Self::Compact) || (matches!(self, Self::Auto) && width < COMPACT_BELOW)
    }

    /// What the view key flips to: wide from whatever draws compact cards now, else compact.
    #[must_use]
    pub const fn toggled(self, width: usize) -> Self {
        if self.is_compact(width) {
            Self::Wide
        } else {
            Self::Compact
        }
    }
}
