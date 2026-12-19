//! The terminal sidebar's pure core, a port of the list rules of `src/sidebar.ts`.
//!
//! `entry` is what the rules read of a card, `lane` puts a card in its group, `sort` and `focus` order and trim the
//! list, and `scroll` fits it to the pane.

mod entry;
mod focus;
mod lane;
mod scroll;
mod sort;
mod text;

pub use entry::{Badge, BarCell, Decor, Entry, Finish, Marks, Progress, Section};
pub use focus::{Arranged, arrange_entries, focus_entries};
pub use lane::{Lane, lane_of, wants_you};
pub use scroll::{body_rows_for, clamp_scroll, pinned_count, pinned_rows_for, scroll_for};
pub use sort::{SidebarSort, sort_entries};
pub use text::{
    BadgedRow, StatusLine, Tint, badged_row, bar_text, duration_text, state_text, status_for,
    wrap_text,
};
