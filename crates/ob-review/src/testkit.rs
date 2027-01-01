//! Reviewers standing in for the providers, which unit tests here cannot link.

use ob_cmd::{Exit, Io};
use ob_env::Env;

use super::reviewers::{CommentReviewer, LocalReviewer, Reviewers};

fn unused(_env: &Env, _args: &[&str], _io: &mut Io<'_>) -> Exit {
    Exit::Code(1)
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
