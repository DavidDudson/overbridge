//! Reviewers standing in for the providers, which unit tests here cannot link.

use ob_cmd::{Exit, Io};
use ob_env::Env;

use super::reviewers::{CommentReviewer, LocalReviewer, Reviewers};

fn unused(_env: &Env, _args: &[&str], _io: &mut Io<'_>) -> Exit {
    Exit::Code(1)
}

/// The ports of a run that reads no provider.
pub(crate) fn ports() -> (ob_provider::Registry, Reviewers, ob_forge::Forge) {
    (
        ob_provider::registry![],
        REVIEWERS,
        ob_provider_github_run::FORGE,
    )
}

pub(crate) const REVIEWERS: Reviewers = Reviewers {
    comments: &[CommentReviewer {
        id: "copilot",
        name: "Copilot",
        login: "copilot",
        duplicate: "copilot-duplicate",
    }],
    local: &[LocalReviewer {
        id: "coderabbit",
        name: "coderabbit-cli",
        run: unused,
    }],
};
