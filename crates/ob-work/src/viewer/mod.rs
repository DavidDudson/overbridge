//! How `diff` pairs rows and styles them for a terminal. Pure, tested against `tests/golden/viewer-core.json`.

pub(crate) mod rows;
pub(crate) mod term;
mod words;

#[cfg(test)]
mod golden_tests;
