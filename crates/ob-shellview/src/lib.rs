//! Pure: no I/O, no async, no other overbridge crate. The frozen corpus in `proto/fixtures/shellview` pins every
//! output. A provider's tool names come in as a [`Vocabulary`].

mod ast;
mod bash_pattern;
mod comments;
#[doc(hidden)]
pub mod corpus;
mod invocations;
pub mod js;
mod kind;
mod quote;
mod redact;
#[cfg(test)]
mod redact_tests;
mod shell_view;
mod split;
mod tokens;
mod vocab;
mod waits;

pub use bash_pattern::{
    MAX_PATTERN, OutputSize, PatternResult, ScriptProfile, bash_pattern, collapse_word,
    failure_class, output_size, running_segment, script_profile, searches, tokenize,
};
pub use comments::blank_comment_quotes;
pub use invocations::{Invocation, command_invocations, invocations, runner_in};
pub use kind::{CheckKind, check_kind, kind_of_name};
pub use quote::{quoted, shell_quote};
pub use redact::{
    JSON_SECRET, KEY_SHAPES, SECRET_ARG, USER_PASS, holds_secret, redact_command, redact_message,
};
pub use shell_view::{
    backticked_data, cd_target, cd_unresolved, path_view, shell_view, strip_heredocs,
};
pub use split::{Refused, split_command};
pub use tokens::command_pieces;
pub use vocab::{Grammar, PackageManager, ToolFacts, Vocabulary};
/// The body of each heredoc of `cmd`; empty when it has none or does not parse.
#[must_use]
pub fn heredoc_bodies(cmd: &str) -> Vec<String> {
    let lines: Vec<&str> = cmd.split('\n').collect();

    ast::heredocs(cmd)
        .into_iter()
        .flatten()
        .filter_map(|doc| lines.get(doc.body_rows))
        .map(|rows| rows.join("\n"))
        .collect()
}

pub use waits::{
    LONG_WAIT_SECONDS, MAX_WATCH_SECONDS, ScriptWait, script_wait, shell_only_watches,
    shell_waits_in_loop,
};
