//! The native front of the overbridge CLI: the read-only commands `ob` serves in-process.
//!
//! `run` answers a command or says it cannot: an odd file shape, a record it cannot label, a name whose sort order is not known here.

mod automation;
mod config_cmd;
pub mod env_vars;
pub mod ext;
pub mod help;
mod locale;
mod logs;
pub mod native_tools;
pub use ob_state::natural;
pub use ob_termtext::table;
pub mod stack;
mod status;
mod status_facts;

use ob_provider::Registry as Providers;

pub use ob_config::{Registry, SectionInfo, load_root_layers, parse_yaml};
pub use ob_env::{Env, env, package_dir, repos};
pub use ob_git::worktree::{self as git, Cli as GitCli, Git};

/// The commands served here, as the leading words `ob` routes on.
pub const PORTED: &[&[&str]] = &[
    &["status"],
    &["config"],
    &["ext"],
    &["logs"],
    &["automation"],
    &["help"],
    &["-h"],
    &["--help"],
    &["native-tools"],
    // a bare `ob` prints the help: an empty row matches no words
    &[],
];

/// What a command produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The text to print to stdout; the command succeeded.
    Done(String),
    /// The text to print to stdout and to stderr; the command succeeded.
    Logged { stdout: String, stderr: String },
    /// Not answered here.
    Fallback,
    /// The command failed: print `overbridge: <message>` to stderr and exit 1.
    Failed(String),
}

/// Run `args` (the words after the program name).
pub fn run(env: &Env, git: &dyn Git, args: &[String]) -> Outcome {
    run_with_sections(
        env,
        git,
        args,
        (&Registry::default(), ob_provider::registry![]),
    )
}

/// As [`run`], with what this build links: `config show`, `check` and `schema` cover the sections, and `config root`
/// lists the providers' default `guard.require-check`.
pub fn run_with_sections(
    env: &Env,
    git: &dyn Git,
    args: &[String],
    (sections, providers): (&Registry, Providers),
) -> Outcome {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let text = match words.as_slice() {
        ["status", rest @ ..] => {
            return status::parse_flags(rest)
                .and_then(|flags| status::render(env, git, flags))
                .map_or_else(|err| Outcome::Failed(err.to_string()), Outcome::Done);
        }
        ["config", rest @ ..] => return config_cmd::run(env, git, rest, (sections, providers)),
        ["repo", "ls" | "list"] => repos::list(env),
        ["ext", rest @ ..] => {
            return ext::run(env, git, std::env::var("HOME").ok().as_deref(), rest).map_or_else(
                |failure| Outcome::Failed(failure.to_string()),
                Outcome::Done,
            );
        }
        ["automation", rest @ ..] => {
            return automation::run(env, rest)
                .map_or_else(|err| Outcome::Failed(err.to_string()), Outcome::Done);
        }
        ["logs", rest @ ..] => {
            return logs::run(env, rest)
                .map_or_else(|err| Outcome::Failed(err.to_string()), Outcome::Done);
        }
        ["help" | "-h" | "--help"] | [] => Some(help::text(
            &std::env::var("PATH").unwrap_or_default(),
            ob_proc::next_major(),
        )),
        ["native-tools", rest @ ..] => {
            return native_tools::run(rest).map_or_else(
                |failure| Outcome::Failed(failure.to_string()),
                Outcome::Done,
            );
        }
        _ => None,
    };

    text.map_or(Outcome::Fallback, Outcome::Done)
}
