//! `overbridge propose-ui decide`: one decision on a proposal of the propose-changes gate.

mod act;
mod decide;

pub const ROUTES: &[&[&str]] = &[&["propose-ui"]];

pub use act::{ActDeps, Action, act};
pub use decide::decide;
