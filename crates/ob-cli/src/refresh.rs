//! The refresh commands: they print nothing to stdout, write a cache under `<meta>`, report on stderr and set an exit code, so
//! `ob` runs them as clients (like `check`) instead of as text commands.

use crate::env::Env;
use crate::git::Git;

/// How a refresh command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// The process exit code; the log lines were written.
    Code(i32),
    /// Not answered natively and nothing was written or logged: run the TypeScript CLI with the same arguments.
    Fallback,
}

/// The commands served here, as the leading words `ob` routes on.
pub const CLIENT_COMMANDS: &[&[&str]] = &[&["worklist", "refresh"], &["top", "refresh"]];

/// Run `args` (the words after the program name); `log` receives each stderr line.
pub fn run(env: &Env, git: &dyn Git, args: &[String], log: &mut dyn FnMut(&str)) -> Exit {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();

    match words.as_slice() {
        ["worklist", "refresh", rest @ ..] => crate::worklist_refresh::run(env, git, rest, log),
        ["top", "refresh", rest @ ..] => crate::top_refresh::run(env, git, rest, log),
        _ => Exit::Fallback,
    }
}
