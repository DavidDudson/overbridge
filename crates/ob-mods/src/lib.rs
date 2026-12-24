//! `overbridge mods` and `overbridge upgrade` (`src/mods.ts`, `src/mods-cmd.ts` and `src/upgrade.ts`): the user's Claude Code
//! mods folder, and the release upgrade that repoints Claude's plugin marketplace.
//!
//! Every process this runs goes through [`Runner`], so the commands are tested against scripted `git`, `claude` and `pnpm`.

mod args;
mod deps;
mod fail;
mod install;
mod list;
mod model;
mod runner;
mod shadow;
mod update;
mod upgrade;

use std::path::{Path, PathBuf};

use crate::args::parse;
use crate::deps::Deps;
use crate::fail::{Fail, Res};
use crate::upgrade::Setup;

pub use crate::runner::{Run, Runner, System};

/// The words `ob` runs in Rust.
pub const ROUTES: &[&[&str]] = &[&["mods"], &["upgrade"]];

const USAGE: &str =
    "usage: overbridge mods install <git-url|path> [--name x] | update [name] | ls | rm <name>";

/// Why an agent may not change mods.
const AGENT_REFUSAL: &str = "mods change what every workspace Claude loads, so only the user may change them. Ask the user to run this in a terminal outside Claude";

/// Where the commands read the world from.
#[derive(Debug, Clone)]
pub struct Ctx {
    /// The workspaces root; its `config.yml` is the root config.
    pub root: PathBuf,
    /// The user's home folder.
    pub home: PathBuf,
    /// `CLAUDE_CONFIG_DIR`.
    pub claude_config: Option<String>,
    /// The overbridge package folder: the one that holds `mods/` and the plugin marketplace.
    pub package: Option<PathBuf>,
    /// Whether Claude runs this process: `CLAUDECODE` is set, or `claude` is an ancestor.
    pub under_claude: bool,
    /// The program (and leading words) that runs the overbridge CLI for the checks `upgrade` ends with.
    pub cli: Vec<String>,
    /// The time now, in milliseconds since the epoch.
    pub now_ms: u64,
}

/// Where the commands print.
#[derive(Clone, Copy)]
pub struct Io<'io> {
    /// One line to stdout.
    pub out: &'io dyn Fn(&str),
    /// One line to stderr.
    pub err: &'io dyn Fn(&str),
}

impl std::fmt::Debug for Io<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Io").finish_non_exhaustive()
    }
}

/// The root config's `mods-dir` and `bundled-mods`.
fn root_settings(ctx: &Ctx) -> Res<(PathBuf, bool)> {
    let file = ctx.root.join("config.yml");
    let layers = ob_config::load_root_layers(&file).map_err(|err| Fail(err.to_string()))?;
    let json = layers.to_json();
    let configured = json.get("modsDir").and_then(serde_json::Value::as_str);
    let enabled = json
        .get("bundledMods")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);

    Ok((
        ob_ws::mods_dir(
            configured,
            &ctx.home,
            ctx.claude_config.as_deref(),
            &ctx.root,
        ),
        enabled,
    ))
}

fn mods_command(ctx: &Ctx, runner: &dyn Runner, io: &Io<'_>, rest: &[String]) -> Res<i32> {
    let parsed = parse(rest)?;
    let mut words = parsed.words.iter().map(String::as_str);
    let sub = words.next().unwrap_or("ls");
    let (arg, extra) = (words.next(), words.next());

    if extra.is_some() || (parsed.name.is_some() && sub != "install") {
        return Err(Fail::new(USAGE));
    }
    if sub != "ls" && ctx.under_claude {
        return Err(Fail::new(AGENT_REFUSAL));
    }
    let (dir, enabled) = root_settings(ctx)?;
    let bundled = ctx.package.as_ref().map(|package| package.join("mods"));
    let deps = Deps {
        dir: &dir,
        bundled: bundled.as_deref(),
        bundled_enabled: enabled,
        runner,
        out: io.out,
    };

    match (sub, arg) {
        ("install", Some(source)) => {
            install::install(&deps, source, parsed.name.as_deref()).map(|()| 0)
        }
        ("update", name) => update::update(&deps, name).map(|failed| i32::from(failed > 0)),
        ("ls", None) => print_mods(&deps).map(|()| 0),
        ("rm", Some(name)) => list::remove(&deps, name).map(|()| 0),
        _ => Err(Fail::new(USAGE)),
    }
}

fn print_mods(deps: &Deps<'_>) -> Res<()> {
    let hint = if model::list_mods(deps.dir).is_empty() {
        vec![format!("no mods installed in {}", deps.dir.display())]
    } else {
        Vec::new()
    };
    let mut lines = hint;

    lines.extend(list::lines(deps)?);
    deps.say(&lines.join("\n"));

    Ok(())
}

/// A time stamp for a folder name: the ISO time with `:` and `.` written as `-`.
fn stamp(now_ms: u64) -> String {
    ob_gh::iso_text(now_ms).replace([':', '.'], "-")
}

fn upgrade_command(ctx: &Ctx, runner: &dyn Runner, io: &Io<'_>, rest: &[String]) -> Res<i32> {
    if rest.len() > 1 {
        return Err(Fail::new(upgrade::USAGE));
    }
    let (dir, enabled) = root_settings(ctx)?;
    let deps = Deps {
        dir: &dir,
        bundled: None,
        bundled_enabled: enabled,
        runner,
        out: io.out,
    };
    let root_config = ctx.root.join("config.yml");
    let stamped = stamp(ctx.now_ms);

    upgrade::upgrade(
        &deps,
        &Setup {
            root: &ctx.root,
            root_config: &root_config,
            cli: &ctx.cli,
            mods_refusal: ctx.under_claude.then_some(AGENT_REFUSAL),
            running: ctx.package.as_deref().map(Path::new),
            stamp: &stamped,
            bundled_enabled: enabled,
        },
        rest.first().map(String::as_str),
    )
}

/// Run `mods` or `upgrade` (`words` start with the command): the exit code.
#[must_use]
pub fn run(ctx: &Ctx, runner: &dyn Runner, io: &Io<'_>, words: &[String]) -> i32 {
    let done = match words.split_first() {
        Some((first, rest)) if first == "mods" => mods_command(ctx, runner, io, rest),
        Some((first, rest)) if first == "upgrade" => upgrade_command(ctx, runner, io, rest),
        _ => Err(Fail::new("not a mods command")),
    };

    done.unwrap_or_else(|fail| {
        (io.err)(&format!("overbridge: {}", fail.0));

        1
    })
}
