//! The ports of the reviewers outside the panel. An `ob-provider-*-run` crate implements each and a binary
//! links it.

use ob_cmd::{Exit, Io};
use ob_env::Env;

/// A reviewer run on this machine by its CLI, beside the panel.
#[derive(Clone, Copy, Debug)]
pub struct LocalReviewer {
    /// Names its `review <id> <dir>` command, its `review.<id>` config block and its `plan.json` key.
    pub id: &'static str,
    /// Its name in the panel, `review.personas` and `review.exclude`.
    pub name: &'static str,
    /// `review <id> <words>`.
    pub run: fn(&Env, &[&str], &mut Io<'_>) -> Exit,
}

/// A reviewer whose comments already on the PR the panel dedupes its findings against.
#[derive(Clone, Copy, Debug)]
pub struct CommentReviewer {
    /// Names its `<id>.jsonl` file and its keys in `plan.json` and `aggregate.json`.
    pub id: &'static str,
    /// Its name in the report.
    pub name: &'static str,
    /// The case-insensitive `jq` pattern its login matches.
    pub login: &'static str,
    /// The history outcome of a finding it had already raised.
    pub duplicate: &'static str,
}

/// The linked reviewers, each list in the order output follows.
#[derive(Clone, Copy, Debug, Default)]
pub struct Reviewers {
    pub comments: &'static [CommentReviewer],
    pub local: &'static [LocalReviewer],
}
