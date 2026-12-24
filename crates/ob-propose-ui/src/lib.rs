//! `overbridge propose-ui`: the review pane of the propose-changes gate.

mod act;
mod decide;
mod editor;
mod error;
#[cfg(test)]
mod golden_tests;
mod input;
mod text;
mod tty;
mod ui;
mod word;

pub const ROUTES: &[&[&str]] = &[&["propose-ui"]];

pub use act::{ActDeps, act};
pub use decide::decide;
pub use error::DecideError;
pub use tty::{Pane, review_pane};
pub use ui::Action;
