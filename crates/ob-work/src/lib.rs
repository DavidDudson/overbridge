//! The work-item commands as native clients: each owns its stdout, stderr and exit code.
//!
//! `run` answers a command or says it cannot, in which case the caller runs the TypeScript CLI with nothing
//! printed. Whatever TypeScript words (a failure, a usage error, an input this port does not read) is
//! `Exit::Fallback`: a native answer is the output TypeScript prints, byte for byte.

use std::io::Write;

use ob_cli::Env;

pub mod ahead;
pub mod git;
pub mod phase;
pub mod whoami;

/// The commands served here, as the leading words `ob` routes on.
pub const ROUTES: &[&[&str]] = &[&["whoami"], &["phase"], &["ahead"]];

/// How a command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// The exit status; the command printed what it prints.
    Code(i32),
    /// Nothing was printed or changed: run the TypeScript CLI with the same arguments.
    Fallback,
}

/// The process context a command runs in, apart from `Env`: the clock and the two output streams.
pub struct Io<'a> {
    pub now_ms: u64,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

/// Run `args` (the words from the command name on).
pub fn run(env: &Env, args: &[String], io: &mut Io<'_>) -> Exit {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();

    match words.as_slice() {
        ["whoami"] => whoami::run(env, io),
        ["phase", rest @ ..] => phase::run(env, rest, io),
        ["ahead", rest @ ..] => ahead::run(env, &git::GitProc, rest, io),
        _ => Exit::Fallback,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_route_is_answered_or_falls_back_never_panics() {
        let env = Env {
            root: std::path::PathBuf::from("/nonexistent"),
            cwd: std::path::PathBuf::from("/nonexistent"),
            name: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        };

        for route in ROUTES {
            let args: Vec<String> = route.iter().map(|w| (*w).to_owned()).collect();

            assert_eq!(run(&env, &args, &mut io), Exit::Fallback, "{route:?}");
        }
    }
}
