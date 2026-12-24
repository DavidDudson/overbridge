//! `overbridge turns`: the turns panel above Claude. `category` is what a turn was doing, `model` the
//! entries, rows and selection, `render` the lines that draw them.

pub use ob_turn::category;

pub mod app;
pub mod editor;
pub mod host;
pub mod model;
pub mod render;

#[cfg(test)]
mod app_tests;
#[cfg(test)]
mod golden_tests;
