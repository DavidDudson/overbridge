//! `overbridge item view|from-branch|branch|assigned` (`src/item.ts`): read a work item from the repo's tracker.
//!
//! The tracker is the repo's `project-management` block; `gh` or `jira` is asked through [`pm::Cli`]. Every failure is worded
//! here as `overbridge: <message>` with exit 1. Flags follow Node's strict `parseArgs` over the options `item` declares, so
//! a flag that another `item` action takes (such as `--done`) is accepted and ignored.

mod brief;
mod brief_run;
mod pm;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use ob_cli::{Env, Git};
use serde_json::Value;

pub(crate) use pm::{Cli, Proc};
use pm::{Provider, Settings};

use crate::{Exit, Io, Server};

/// Why an `item` command stopped, as the message after `overbridge: `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal(pub(crate) String);

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self(message)
    }
}

/// The `item` options that take a value.
const VALUE_OPTIONS: &[&str] = &[
    "title",
    "body",
    "body-file",
    "label",
    "parent",
    "gap",
    "gap-file",
];

/// The `item` options that are bare flags.
const FLAG_OPTIONS: &[&str] = &["tech-debt", "done", "partial"];

/// What the flags of an `item` action came to.
#[derive(Debug, Default, PartialEq, Eq)]
struct Parsed {
    title: Option<String>,
    fresh: bool,
    positionals: Vec<String>,
}

/// Whether `value` reads as another option, so a value-taking option before it is missing its value.
fn option_like(value: &str) -> bool {
    value.len() > 1 && value.starts_with('-')
}

/// `args` as Node's strict `parseArgs` reads them, or its error text.
fn parse(args: &[&str], values: &[&str], flags: &[&str]) -> Result<Parsed, Refusal> {
    let mut parsed = Parsed::default();
    let mut rest = args.iter().copied();

    while let Some(arg) = rest.next() {
        if arg == "--" {
            parsed.positionals.extend(rest.by_ref().map(str::to_owned));

            break;
        }
        let Some(long) = arg.strip_prefix("--") else {
            if option_like(arg) {
                let short: String = arg.chars().take(2).collect();

                return Err(Refusal(unknown(&short)));
            }
            parsed.positionals.push(arg.to_owned());

            continue;
        };
        let (name, inline) = match long.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (long, None),
        };

        if flags.contains(&name) {
            if name == "fresh" {
                parsed.fresh = true;
            }

            if inline.is_some() {
                return Err(Refusal(format!(
                    "Option '--{name}' does not take an argument"
                )));
            }
        } else if values.contains(&name) {
            let value = match inline {
                Some(value) => value.to_owned(),
                None => match rest.next() {
                    None => {
                        return Err(Refusal(format!(
                            "Option '--{name} <value>' argument missing"
                        )));
                    }
                    Some(next) if option_like(next) => {
                        return Err(Refusal(format!(
                            "Option '--{name}' argument is ambiguous.\nDid you forget to specify the option argument for '--{name}'?\nTo specify an option argument starting with a dash use '--{name}=-XYZ'."
                        )));
                    }
                    Some(next) => next.to_owned(),
                },
            };

            if name == "title" {
                parsed.title = Some(value);
            }
        } else {
            return Err(Refusal(unknown(&format!("--{name}"))));
        }
    }

    Ok(parsed)
}

fn unknown(option: &str) -> String {
    format!(
        "Unknown option '{option}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{option}\""
    )
}

/// A failure: `overbridge: <message>` on stderr and exit 1.
fn refuse(io: &mut Io<'_>, message: &str) -> Exit {
    writeln!(io.err, "overbridge: {message}").unwrap_or_default();

    Exit::Code(1)
}

/// What an action prints, or the message that says why it failed.
fn act(
    action: &str,
    provider: &Provider<'_>,
    pm: &Value,
    parsed: &Parsed,
    current_branch: &dyn Fn() -> String,
) -> Result<String, Refusal> {
    let id = parsed.positionals.first().map(String::as_str);
    let require_id =
        || id.ok_or_else(|| format!("overbridge item {action}: an item id is required"));

    match action {
        "view" => {
            let id = require_id()?;
            let title = provider
                .title(id)?
                .ok_or_else(|| format!("{id}: not found"))?;

            Ok(
                serde_json::json!({"id": id, "title": title, "url": provider.link(id)?})
                    .to_string(),
            )
        }
        // a branch that names no item is an answer, not an error: print null and exit 0
        "from-branch" => {
            let branch = id.map_or_else(current_branch, str::to_owned);
            let found = ob_ws::item_id_of(Some(pm), Some(&branch));

            Ok(if found.is_empty() {
                "null".to_owned()
            } else {
                found
            })
        }
        "branch" => {
            let id = require_id()?;
            let title = match &parsed.title {
                Some(given) => given.clone(),
                None => provider
                    .title(id)?
                    .ok_or_else(|| format!("{id}: not found; pass --title"))?,
            };

            provider.branch_name(id, &title)
        }
        _ => Ok(Value::Array(
            provider
                .assigned()?
                .iter()
                .map(pm::WorkItem::json)
                .collect(),
        )
        .to_string()),
    }
}

/// What a run reads through, in place of the real programs: `gh` and `jira`, and the brief's facts.
#[derive(Clone, Copy)]
pub(crate) struct Seams<'run> {
    pub cli: Option<&'run dyn Cli>,
    pub facts: Option<&'run dyn brief::Facts>,
    pub server: &'run dyn Server,
}

impl<'run> Seams<'run> {
    /// The real programs, asking `server` what a read needs from it.
    pub(crate) const fn real(server: &'run dyn Server) -> Self {
        Self {
            cli: None,
            facts: None,
            server,
        }
    }
}

/// The repo folder and its resolved config, or the refusal.
fn config_of(env: &Env, git: &dyn Git, io: &mut Io<'_>) -> Result<(PathBuf, Value), Exit> {
    let dir = git.toplevel(&env.cwd).unwrap_or_else(|| env.cwd.clone());
    let dir_text = dir.to_string_lossy().into_owned();

    ob_cli::config_get::resolve(env, git, Some(&dir_text))
        .map(|config| (dir, config))
        .ok_or_else(|| refuse(io, &format!("cannot read the config of {dir_text}")))
}

/// `item brief <id> [--fresh]`.
fn brief(env: &Env, git: &dyn Git, seams: Seams<'_>, rest: &[&str], io: &mut Io<'_>) -> Exit {
    let parsed = match parse(rest, &[], &["fresh"]) {
        Ok(parsed) => parsed,
        Err(message) => return refuse(io, &message.0),
    };
    let [id] = parsed.positionals.as_slice() else {
        return refuse(io, brief_run::USAGE);
    };
    let (dir, config) = match config_of(env, git, io) {
        Ok(found) => found,
        Err(exit) => return exit,
    };
    let proc = Proc(&dir);
    let world = brief_run::World {
        dir: &dir,
        env,
        server: seams.server,
    };

    brief_run::run(
        brief_run::Setup {
            dir: &dir,
            config: &config,
            cli: seams.cli.unwrap_or(&proc),
            facts: seams.facts.unwrap_or(&world),
            own: env.name.clone(),
        },
        (id, parsed.fresh),
        io,
    )
}

/// `item <action> ...` for `view`, `from-branch`, `branch`, `assigned` and `brief`; `args` start at the action.
pub(crate) fn run(
    env: &Env,
    git: &dyn Git,
    seams: Seams<'_>,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let Some((action, rest)) = args.split_first() else {
        return refuse(io, "usage: overbridge item <action>");
    };

    if *action == "brief" {
        return brief(env, git, seams, rest, io);
    }
    let (dir, config) = match config_of(env, git, io) {
        Ok(found) => found,
        Err(exit) => return exit,
    };
    let dir_text = dir.to_string_lossy().into_owned();
    let block = config.get("projectManagement");
    let Some((block, settings)) =
        block.and_then(|found| Some((found, Settings::from_json(found)?)))
    else {
        return refuse(
            io,
            &format!(
                "{dir_text}: no project-management in overbridge.yml (see 'overbridge config show')"
            ),
        );
    };
    let proc = Proc(&dir);
    let provider = match Provider::new(settings, seams.cli.unwrap_or(&proc)) {
        Ok(provider) => provider,
        Err(message) => return refuse(io, &message.0),
    };
    let parsed = match parse(rest, VALUE_OPTIONS, FLAG_OPTIONS) {
        Ok(parsed) => parsed,
        Err(message) => return refuse(io, &message.0),
    };
    let current = || crate::git::run(&dir, &["branch", "--show-current"]).unwrap_or_default();

    match act(action, &provider, block, &parsed, &current) {
        Ok(text) => match writeln!(io.out, "{text}") {
            Ok(()) => Exit::Code(0),
            Err(_) => Exit::Code(1),
        },
        Err(message) => refuse(io, &message.0),
    }
}
