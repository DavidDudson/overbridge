//! The GPUI side of the screensaver: what shows, at what scale, and when it redraws.

mod cache;
mod scale;
mod view;

pub use view::Screensaver;
