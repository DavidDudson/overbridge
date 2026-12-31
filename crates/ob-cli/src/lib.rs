//! The native front of the overbridge CLI: the read-only commands `ob` serves in-process.
//!
//! `run` answers a command or says it cannot: an odd file shape, a record it cannot label, a name whose sort order is not known here.

mod automation;
pub mod bun_hash;
mod config_cmd;
pub mod config_get;
pub mod diff_settings;
pub mod env_vars;
pub mod ext;
pub mod gh_facts;
pub mod git;
pub mod help;
mod job_needs;
mod js_text;
mod locale;
mod logs;
pub mod native_tools;
pub use ob_state::natural;
pub use ob_termtext::table;
pub mod prlist_refresh;
pub mod prlist_rows;
#[cfg(test)]
mod prlist_rows_tests;
pub mod prlist_status;
pub mod refresh;
pub mod shared_read;
pub mod stack;
mod status;
mod status_facts;
mod top_buttons;
mod top_item;
pub mod top_json;
mod top_outcome;
mod top_prs;
pub mod top_refresh;
pub mod worklist;
pub mod worklist_board;
mod worklist_detail;
pub mod worklist_guess;
pub mod worklist_jira;
mod worklist_join;
pub mod worklist_levels;
pub mod worklist_link;
mod worklist_merged;
mod worklist_pr;
pub mod worklist_refresh;
pub mod worklist_values;
mod worklist_waits;

pub use automation::automation_log;
pub use config_cmd::{ProviderConfig, provider_config};
pub use git::{Cli as GitCli, Git};
pub use job_needs::needs_at;
use ob_provider::Registry as Providers;

pub use ob_config::{Registry, SectionInfo, load_root_layers, parse_yaml};
pub use ob_env::{Env, env, package_dir, repos};

/// The commands served here, as the leading words `ob` routes on.
pub const PORTED: &[&[&str]] = &[
    &["status"],
    &["config"],
    &["ext"],
    &["worklist", "guess"],
    &["worklist", "levels"],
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
        ["worklist", "guess", rest @ ..] => {
            let runner = worklist_board::CommandRunner;

            return worklist_guess::run(&env.meta(), rest, ob_proc::under_agent(), &runner)
                .map_or_else(|err| Outcome::Failed(err.to_string()), Outcome::Done);
        }
        ["worklist", "levels", rest @ ..] => {
            return worklist_levels::run(&env.meta(), rest)
                .map_or_else(|err| Outcome::Failed(err.to_string()), Outcome::Done);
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
