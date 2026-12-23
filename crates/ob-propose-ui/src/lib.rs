//! `overbridge propose-ui`: the review pane of the propose-changes gate. `ui` is the keys and the screen, `act` what a key does to the
//! tree and the batch, `tty` the terminal loop.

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

/// The words `ob` runs in Rust.
pub const ROUTES: &[&[&str]] = &[&["propose-ui"]];

pub use act::{ActDeps, act};
pub use decide::decide;
pub use error::DecideError;
pub use tty::{Pane, review_pane};
pub use ui::Action;
