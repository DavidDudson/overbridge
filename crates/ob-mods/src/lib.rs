//! `overbridge mods`: the commands that list and remove the Claude Code mods every workspace Claude loads (`src/mods-cmd.ts`
//! and `src/mods.ts`, layer by layer, epic #801, #805). Served so far: `mods`, `mods ls` and `mods rm`.

mod failure;
mod folder;
mod ls;
mod market;
mod rm;

use std::path::Path;

use crate::failure::Failure;
use crate::folder::list_mods;
use crate::ls::Bundled;

pub use ob_ws::package_dir;

/// The words `ob` runs in Rust.
pub const ROUTES: &[&[&str]] = &[&["mods"]];

const USAGE: &str =
    "usage: overbridge mods install <git-url|path> [--name x] | update [name] | ls | rm <name>";

const REFUSED: &str = "mods change what every workspace Claude loads, so only the user may change them: ask them to run this in a terminal outside Claude";

/// What a command printed and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// How a program ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs a program and reports how it went; a program that cannot start is a failed run. Tests pass a fake, so no real git or claude runs.
pub trait Runner: std::fmt::Debug {
    fn run(&self, argv: &[&str], cwd: Option<&Path>) -> Run;
}

/// What the commands read from the machine.
#[derive(Debug)]
pub struct Env<'env> {
    /// The overbridge root, whose `config.yml` names the mods folder.
    pub root: &'env Path,
    pub home: &'env Path,
    /// `CLAUDE_CONFIG_DIR`.
    pub claude_config: Option<&'env str>,
    /// The mods that ship with overbridge, when the package is known.
    pub bundled: Option<&'env Path>,
    /// Whether an agent runs this process: it may list mods, not change them.
    pub under_agent: bool,
    pub runner: &'env dyn Runner,
}

impl Reply {
    fn said(text: &str) -> Self {
        Self {
            code: 0,
            stdout: format!("{text}\n"),
            stderr: String::new(),
        }
    }

    fn failed(failure: &Failure) -> Self {
        Self {
            code: 1,
            stdout: String::new(),
            stderr: format!("overbridge: {failure}\n"),
        }
    }
}

/// Run `overbridge mods <argv>`; none for a command this crate does not serve, nothing printed.
#[must_use]
pub fn run(argv: &[String], env: &Env<'_>) -> Option<Reply> {
    let sub = argv.first().map_or("ls", String::as_str);

    if !matches!(sub, "ls" | "rm") || argv.iter().skip(1).any(|word| word.starts_with('-')) {
        return None;
    }
    if argv.len() > 2 {
        return Some(Reply::failed(&Failure::new(USAGE)));
    }
    if sub != "ls" && env.under_agent {
        return Some(Reply::failed(&Failure::new(REFUSED)));
    }

    Some(match (sub, argv.get(1)) {
        ("ls", None) => ls(env),
        ("rm", Some(name)) => rm(env, name),
        _ => Reply::failed(&Failure::new(USAGE)),
    })
}

/// The mods folder and whether the bundled mods are on, from the root config.
fn folders(env: &Env<'_>) -> Result<(std::path::PathBuf, bool), Failure> {
    let layers = ob_config::load_root_layers(&env.root.join("config.yml"))
        .map_err(|fault| Failure::new(fault.to_string()))?;
    let json = layers.to_json();
    let configured = json.pointer("/modsDir").and_then(serde_json::Value::as_str);

    Ok((
        ob_ws::mods_dir(configured, env.home, env.claude_config, env.root),
        json.pointer("/bundledMods")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true),
    ))
}

fn ls(env: &Env<'_>) -> Reply {
    let (dir, enabled) = match folders(env) {
        Ok(found) => found,
        Err(failure) => return Reply::failed(&failure),
    };
    let bundled = env.bundled.map(|shipped| Bundled {
        dir: shipped,
        enabled,
    });
    let hint = if list_mods(&dir).is_empty() {
        vec![format!("no mods installed in {}", dir.display())]
    } else {
        Vec::new()
    };

    match ls::lines(env, &dir, bundled) {
        Ok(lines) => Reply::said(&[hint, lines].concat().join("\n")),
        Err(failure) => Reply::failed(&failure),
    }
}

fn rm(env: &Env<'_>, name: &str) -> Reply {
    match folders(env).and_then(|(dir, _)| rm::remove(&dir, name)) {
        Ok(line) => Reply::said(&line),
        Err(failure) => Reply::failed(&failure),
    }
}
