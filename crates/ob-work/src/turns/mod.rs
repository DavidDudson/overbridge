//! `overbridge turns`: the panel above Claude. `category`: what a turn was doing; `model`: entries, rows, selection; `render`: lines.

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
