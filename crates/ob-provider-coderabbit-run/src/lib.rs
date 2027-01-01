//! The `CodeRabbit` CLI behind the local reviewer port.

mod run;
mod stream;
#[cfg(test)]
mod tests;

use ob_review::LocalReviewer;

/// The name `review.personas` and `review.exclude` use for it.
const NAME: &str = "coderabbit-cli";

pub const REVIEWER: LocalReviewer = LocalReviewer {
    id: "coderabbit",
    name: NAME,
    run: run::run,
};
