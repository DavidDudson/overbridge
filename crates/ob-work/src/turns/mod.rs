//! `overbridge turns`: the turns panel above Claude (`src/turns.ts`, `src/turns-run.ts`). `category` is what a turn was doing, `model` the
//! entries, rows and selection, `render` the lines that draw them.

pub mod category;
pub mod model;
pub mod render;

#[cfg(test)]
mod golden_tests;
