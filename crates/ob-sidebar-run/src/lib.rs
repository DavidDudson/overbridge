//! The terminal sidebar's host: `ob-sidebar` on a terminal through `ob-pane`.

mod app;
mod history;
mod tabs;

pub use app::{App, Look, Looks, Poll, Settled, World};
pub use history::{History, Travelled, move_with_history, read_history, travel, visit};
pub use tabs::MuxTabs;
