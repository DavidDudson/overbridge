//! Shell command views and Bash call patterns, ported from `src/shell-view.ts` and `src/bash-pattern.ts`.
//!
//! Pure: no I/O, no async, no dependency on another overbridge crate. Every function returns what its TypeScript
//! twin returns for the same input; the frozen corpus in `proto/fixtures/shellview`
//! holds the two together.

mod bash_pattern;
#[doc(hidden)]
pub mod corpus;
mod invocations;
/// JavaScript string and regex behaviour the ports depend on.
pub mod js;
mod quote;
mod redact;
#[cfg(test)]
mod redact_tests;
mod shell_view;
mod split;

pub use bash_pattern::{
    MAX_PATTERN, OutputSize, PatternResult, ScriptProfile, bash_pattern, collapse_word,
    failure_class, output_size, running_segment, script_profile, tokenize,
};
pub use invocations::{Invocation, command_invocations, invocations, runner_in};
pub use quote::shell_quote;
pub use redact::redact_command;
pub use shell_view::{backticked_data, cd_target, path_view, shell_view, strip_heredocs};
pub use split::{Refused, split_command};
