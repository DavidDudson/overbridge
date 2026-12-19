//! `overbridge turns`: the turns panel above Claude (`src/turns.ts`, `src/turns-run.ts`). `category` is what a turn was doing, `model` the
//! entries, rows and selection, `render` the lines that draw them.

pub mod app;
pub mod category;
pub mod editor;
pub mod host;
pub mod model;
pub mod render;

#[cfg(test)]
mod app_tests;
#[cfg(test)]
mod golden_tests;
