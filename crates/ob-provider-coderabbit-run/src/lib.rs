//! The `CodeRabbit` CLI behind the local reviewer port, and the PR reviewer behind the review bot port.

mod classify;
mod request;
mod run;
mod status;
mod stream;
#[cfg(test)]
mod tests;

use ob_review::LocalReviewer;
pub use status::BOT;

/// The name `review.personas` and `review.exclude` use for it.
const NAME: &str = "coderabbit-cli";

pub const REVIEWER: LocalReviewer = LocalReviewer {
    id: "coderabbit",
    name: NAME,
    run: run::run,
};
