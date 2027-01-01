//! `ob check`: parse the arguments, find the workspace and repo, and enter the repo's dev shell.
//!
//! A refusal carries the message printed as `overbridge: <message>` (exit 1).

use std::path::{Path, PathBuf};

use ob_config::{ConfigError, Json, load_config_file, load_root_layers};
use ob_env::Env;
use ob_shellview::CheckKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parse {
    Run(Box<Parsed>),
    /// One of the `--changed`, `--assertions`, `--pre-commit` and `--graph-build` modes.
    Mode(Box<ModeRun>),
    /// Fail with this text (exit 1).
    Refuse(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Changed,
    Assertions,
    PreCommit,
    /// `--fails-on-base`: the one mode that takes a command.
    FailsOnBase,
    GraphBuild(String),
}

/// A mode's arguments: where it runs (`at`, with an empty command) and what the mode itself takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeRun {
    pub mode: Mode,
    pub at: Parsed,
    pub base: Option<String>,
    /// `--targets`, split on commas, trimmed, empty entries dropped; `None` when none were given.
    pub targets: Option<Vec<String>>,
    /// `-p`, split the same way.
    pub projects: Option<Vec<String>>,
    pub only: bool,
    pub affected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub repo: Option<String>,
    pub ws: Option<String>,
    pub dir: Option<String>,
    pub timeout_seconds: Option<u64>,
    pub force: bool,
    pub fresh: bool,
    pub quiet: bool,
    /// Last lines to print, at least 1.
    pub tail: Option<u64>,
    /// The `--grep` source, already known to compile.
    pub grep: Option<String>,
    /// Everything after the first `--`.
    pub command: Vec<String>,
    pub mode: CheckRunMode,
}

pub use crate::args_error::{GrepError, USAGE};
pub use ob_devshell::{CaptureError, Stop};
use ob_devshell::{is_index, resolve};
use ob_proto::history::CheckRunMode;

#[path = "args_flags.rs"]
mod flags;
#[path = "args_mode.rs"]
mod mode;

use flags::{Command, Flags, read_flags};

/// Compile a `--grep` source with JavaScript regular expression semantics.
///
/// # Errors
/// The failure text, usage included.
pub fn compile_grep(source: &str) -> Result<regress::Regex, GrepError> {
    regress::Regex::new(source).map_err(|_invalid| GrepError {
        text: source.to_owned(),
    })
}

/// How a numeric argument reads under JavaScript's `Number(text)`.
#[derive(Debug, PartialEq, Eq)]
enum Num {
    Int(i64),
    /// An integer too large to hold exactly.
    Huge,
    /// NaN, a fraction or an infinity: not an integer.
    NotInt,
}

fn js_number(text: &str) -> Num {
    let item = ob_shellview::js::trim(text);

    if item.is_empty() {
        return Num::Int(0);
    }

    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = item.strip_prefix(prefix) {
            return match u64::from_str_radix(digits, radix) {
                Ok(total) => i64::try_from(total).map_or(Num::Huge, Num::Int),
                Err(error) if matches!(error.kind(), std::num::IntErrorKind::PosOverflow) => {
                    Num::Huge
                }
                Err(_) => Num::NotInt,
            };
        }
    }

    if !is_decimal_literal(item) {
        return Num::NotInt;
    }
    let Ok(func) = item.parse::<f64>() else {
        return Num::NotInt;
    };

    if !func.is_finite() || func.fract() != 0.0 {
        Num::NotInt
    } else if func.abs() > 9e15 {
        Num::Huge
    } else {
        func.to_string().parse().map_or(Num::NotInt, Num::Int)
    }
}

/// A JavaScript decimal literal other than `Infinity`: optional sign, digits with optional fraction, optional exponent.
fn is_decimal_literal(item: &str) -> bool {
    let body = item.strip_prefix(['+', '-']).unwrap_or(item);
    let (mantissa, exponent) = match body.split_once(['e', 'E']) {
        Some((map_m, error)) => (map_m, Some(error)),
        None => (body, None),
    };
    let digits =
        |string: &str| !string.is_empty() && string.bytes().all(|right| right.is_ascii_digit());
    let mantissa_ok = match mantissa.split_once('.') {
        Some((int, frac)) => {
            (digits(int) || int.is_empty())
                && (digits(frac) || frac.is_empty())
                && !(int.is_empty() && frac.is_empty())
        }
        None => digits(mantissa),
    };
    let exponent_ok =
        exponent.is_none_or(|error| digits(error.strip_prefix(['+', '-']).unwrap_or(error)));

    mantissa_ok && exponent_ok
}

/// A whole number above zero, as `--tail` and `--timeout-seconds` take.
fn positive(text: &str) -> Result<u64, ()> {
    match js_number(text) {
        Num::Int(total) if total >= 1 => Ok(u64::try_from(total).unwrap_or(u64::MAX)),
        Num::Huge => Ok(u64::MAX),
        Num::Int(_) | Num::NotInt => Err(()),
    }
}

pub fn parse(args: &[String]) -> Parse {
    let cut = args.iter().position(|left| left == "--");
    let before = cut.map_or(args, |ch| args.get(..ch).unwrap_or(args));
    let flags = match read_flags(before, Command::Check) {
        Ok(read) => read,
        Err(text) => return Parse::Refuse(text),
    };

    if let Some(mode) = mode::of(&flags) {
        return mode::parse(flags, mode, cut.is_some());
    }
    let tail = match flags.tail.as_deref().map(positive) {
        None => None,
        Some(Ok(total)) => Some(total),
        Some(Err(())) => {
            let got = flags.tail.as_deref().unwrap_or_default();

            return Parse::Refuse(format!(
                "--tail expects a whole number of lines above 0 (got '{got}')\n{USAGE}"
            ));
        }
    };

    if let Some(source) = &flags.grep
        && let Err(refusal) = compile_grep(source)
    {
        return Parse::Refuse(refusal.to_string());
    }
    let command = cut
        .and_then(|ch| args.get(ch.saturating_add(1)..))
        .unwrap_or_default();

    if flags.positionals.len() > 1 || cut.is_none() || command.is_empty() {
        return Parse::Refuse(USAGE.to_owned());
    }
    let timeout_seconds = match flags.timeout.as_deref().map(positive) {
        None => None,
        Some(Ok(total)) => Some(total),
        Some(Err(())) => {
            let got = flags.timeout.as_deref().unwrap_or_default();

            return Parse::Refuse(format!(
                "--timeout-seconds expects a whole number of seconds above 0 (got '{got}')\n{USAGE}"
            ));
        }
    };

    let (force, fresh, quiet) = (flags.on("force"), flags.on("fresh"), flags.on("quiet"));

    let fails_on_base = flags.on("fails-on-base");
    let parsed = Parsed {
        repo: flags.positionals.into_iter().next(),
        ws: flags.ws,
        dir: flags.dir,
        timeout_seconds,
        force,
        fresh,
        quiet,
        tail,
        grep: flags.grep,
        command: command.to_vec(),
        mode: CheckRunMode::Single,
    };

    if !fails_on_base {
        return Parse::Run(Box::new(parsed));
    }

    Parse::Mode(Box::new(ModeRun {
        mode: Mode::FailsOnBase,
        base: flags.base,
        targets: None,
        projects: None,
        only: false,
        affected: false,
        at: parsed,
    }))
}

/// The usage line of `overbridge shell`.
pub const SHELL_USAGE: &str = "usage: overbridge shell <repo> [--ws name] [--dir path] -- <cmd>...";

/// Parse the arguments after `shell`.
///
/// The result is a [`Parsed`] with only the repo, `--ws`, `--dir` and the command set.
#[must_use]
pub fn parse_shell(args: &[String]) -> Parse {
    let Some(at) = args.iter().position(|left| left == "--") else {
        return parse_in_repo(args, Vec::new(), SHELL_USAGE);
    };
    let before = args.get(..at).unwrap_or(args);
    let command = args.get(at.saturating_add(1)..).unwrap_or_default();

    parse_in_repo(before, command.to_vec(), SHELL_USAGE)
}

/// The usage of `overbridge fmt`.
pub const FMT_USAGE: &str = "usage: overbridge fmt <repo> [--ws name] [--dir path]";

/// Parse the arguments after `fmt`: `shell`'s without a command, which the repo's config names.
#[must_use]
pub fn parse_fmt(args: &[String]) -> Parse {
    if args.iter().any(|left| left == "--") {
        return Parse::Refuse(FMT_USAGE.to_owned());
    }
    // a placeholder, replaced once the repo's config is read
    parse_in_repo(args, vec![String::new()], FMT_USAGE)
}

/// One repo, `--ws`, `--dir` and a command that is not empty.
fn parse_in_repo(args: &[String], command: Vec<String>, usage: &str) -> Parse {
    let flags = match read_flags(args, Command::Shell) {
        Ok(read) => read,
        Err(text) => return Parse::Refuse(text),
    };

    if flags.positionals.len() != 1 || command.is_empty() {
        return Parse::Refuse(usage.to_owned());
    }

    Parse::Run(Box::new(Parsed {
        repo: flags.positionals.into_iter().next(),
        ws: flags.ws,
        dir: flags.dir,
        timeout_seconds: None,
        force: false,
        fresh: false,
        quiet: false,
        tail: None,
        grep: None,
        command,
        mode: CheckRunMode::Single,
    }))
}

/// The refusal when the workspace state or a repo's config does not read.
pub(crate) const UNREADABLE: &str = "the workspace state or the repo's config could not be read";

fn refuse<Elem>(text: impl Into<String>) -> Result<Elem, Stop> {
    Err(Stop::Refuse(text.into()))
}

/// The relative path between two absolute, normalised paths.
pub(crate) fn js_relative(from: &Path, to: &Path) -> String {
    let from: Vec<_> = from.components().collect();
    let to: Vec<_> = to.components().collect();
    let common = from
        .iter()
        .zip(&to)
        .take_while(|(left, right)| left == right)
        .count();
    let ups = std::iter::repeat_n("..".to_owned(), from.len().saturating_sub(common));
    let down = to
        .iter()
        .skip(common)
        .map(|ch| ch.as_os_str().to_string_lossy().into_owned());

    ups.chain(down).collect::<Vec<_>>().join("/")
}

/// A first relative segment starting with `..` counts as outside.
fn is_inside(child: &Path, parent: &Path) -> bool {
    let rel = js_relative(parent, child);

    rel.is_empty() || !rel.starts_with("..")
}

/// The repo is the second folder under the root, unless either folder is hidden.
fn repo_of(root: &Path, dir: &Path) -> Option<String> {
    let rel = js_relative(root, dir);

    if rel.is_empty() || rel.starts_with("..") {
        return None;
    }
    let mut parts = rel.split('/');
    let (ws, repo) = (parts.next()?, parts.next()?);

    (!ws.is_empty() && !ws.starts_with('.') && !repo.is_empty() && !repo.starts_with('.'))
        .then(|| repo.to_owned())
}

/// JavaScript key order: array indexes ascending, then the rest in insertion order.
fn js_key_order<'a>(keys: impl Iterator<Item = &'a String>) -> Vec<String> {
    let (mut indexes, others): (Vec<&String>, Vec<&String>) =
        keys.partition(|key_k| is_index(key_k));

    indexes.sort_by_key(|key_k| key_k.parse::<u32>().unwrap_or(u32::MAX));

    indexes.into_iter().chain(others).cloned().collect()
}

/// The repos the workspace `ws` holds, in JavaScript key order.
fn workspace_repos(env: &Env, ws: &str) -> Result<Vec<String>, Stop> {
    let meta = env.meta();
    let state: Json = match std::fs::read_to_string(meta.join("state.json")) {
        Ok(text) => serde_json::from_str(&text)
            .ok()
            .ok_or_else(|| Stop::Refuse(UNREADABLE.to_owned()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && meta.is_dir() => {
            serde_json::json!({ "version": 1, "workspaces": {} })
        }
        Err(_) => return refuse(UNREADABLE),
    };
    let workspaces = state
        .get("workspaces")
        .and_then(Json::as_object)
        .ok_or_else(|| Stop::Refuse(UNREADABLE.to_owned()))?;
    let Some(workspace) = workspaces.get(ws) else {
        return refuse(format!("no workspace '{ws}'"));
    };
    let repos = workspace
        .get("repos")
        .and_then(Json::as_object)
        .ok_or_else(|| Stop::Refuse(UNREADABLE.to_owned()))?;

    Ok(js_key_order(repos.keys()))
}

/// Where a check runs, before the repo's config is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub ws: String,
    pub repo: String,
    pub repos: Vec<String>,
    /// The working folder, moved by `--dir`.
    pub cwd: PathBuf,
}

fn worktree(env: &Env, ws: &str, repo: &str) -> PathBuf {
    resolve(&env.root, &Path::new(ws).join(repo))
}

/// Require a workspace, enter `--dir` when given, then check the repo, in that order.
///
/// # Errors
/// [`Stop::Refuse`] with the text of the failure.
pub fn locate(env: &Env, parsed: &Parsed) -> Result<Located, Stop> {
    let ws = parsed
        .ws
        .clone()
        .or_else(|| env.name.clone())
        .filter(|writer| !writer.is_empty());
    let Some(ws) = ws else {
        return refuse("not inside a workspace. Either cd into one or pass --ws <name>");
    };
    let repos = workspace_repos(env, &ws)?;
    let cwd = match &parsed.dir {
        Some(dir) => enter_dir(env, &ws, &repos, parsed.repo.as_deref(), dir)?,
        None => env.cwd.clone(),
    };
    let here = repo_of(&env.root, &cwd);
    let repo = parsed
        .repo
        .clone()
        .or_else(|| here.filter(|handle| repos.contains(handle)))
        .or_else(|| (repos.len() == 1).then(|| repos.first().cloned()).flatten());
    let Some(repo) = repo else {
        let held = if repos.is_empty() {
            "no repos".to_owned()
        } else {
            repos.join(", ")
        };

        return refuse(format!(
            "name the repo to check in: overbridge check <repo> -- <cmd> ({ws} holds {held})"
        ));
    };

    Ok(Located {
        ws,
        repo,
        repos,
        cwd,
    })
}

fn enter_dir(
    env: &Env,
    ws: &str,
    repos: &[String],
    repo_arg: Option<&str>,
    dir: &str,
) -> Result<PathBuf, Stop> {
    if let Some(res) = repo_arg
        && !repos.iter().any(|elem| elem == res)
    {
        return refuse(format!("{res} is not in {ws}"));
    }
    let repo = repo_arg
        .map(str::to_owned)
        .or_else(|| {
            repos
                .iter()
                .find(|res| is_inside(&env.cwd, &worktree(env, ws, res)))
                .cloned()
        })
        .or_else(|| (repos.len() == 1).then(|| repos.first().cloned()).flatten());
    let base = repo
        .as_ref()
        .map_or_else(|| env.cwd.clone(), |res| worktree(env, ws, res));
    let target = resolve(&base, Path::new(dir));
    let owner = repos
        .iter()
        .find(|res| is_inside(&target, &worktree(env, ws, res)));
    let outside = owner.is_none_or(|opt| repo.as_ref().is_some_and(|res| res != opt));

    if outside {
        let whose = repo.unwrap_or_else(|| format!("every repo of {ws}"));

        return refuse(format!(
            "--dir {dir} resolves to {}, outside {whose}. Give a folder inside the repo, relative to its worktree (--dir libs/ui)",
            target.display()
        ));
    }

    if !target.is_dir() {
        return refuse(format!(
            "--dir {dir}: no folder at {}. Give a folder relative to the repo's worktree (--dir libs/ui)",
            target.display()
        ));
    }

    Ok(target)
}

/// A check's repo, worktree and resolved config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub ws: String,
    pub repo: String,
    pub dir: PathBuf,
    /// Where the command runs: the working folder when it is inside the worktree, else the worktree.
    pub cwd: PathBuf,
    /// The resolved repo config (`checkQueue`, `checkScope`, `checkInputs`, `shell`, ...).
    pub config: Json,
}

impl Target {
    /// The `shell` block of the config, when the repo declares one.
    #[must_use]
    pub fn shell_spec(&self) -> Option<shell::Spec> {
        shell::Spec::from_config(&self.config)
    }

    /// The repo's `check-kinds`: command words or a task name, and the kind they name.
    #[must_use]
    pub fn check_kinds(&self) -> Vec<(String, CheckKind)> {
        self.config
            .get("checkKinds")
            .and_then(Json::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(key, kind)| Some((key.clone(), CheckKind::from_name(kind.as_str()?)?)))
            .collect()
    }
}

/// Check membership, then read the worktree and the repo's config with the root layers.
///
/// # Errors
/// [`Stop::Refuse`] with the text of the failure.
pub fn load(env: &Env, located: &Located) -> Result<Target, Stop> {
    let Located {
        ws,
        repo,
        repos,
        cwd,
    } = located;

    if !repos.contains(repo) {
        return refuse(format!("{repo} is not in {ws}"));
    }
    let dir = worktree(env, ws, repo);
    let config = repo_config(env, &dir, repo)?;
    let cwd = if is_inside(cwd, &dir) {
        cwd.clone()
    } else {
        dir.clone()
    };

    Ok(Target {
        ws: ws.clone(),
        repo: repo.clone(),
        dir,
        cwd,
        config,
    })
}

pub(crate) fn repo_config(env: &Env, dir: &Path, repo: &str) -> Result<Json, Stop> {
    let layers = load_root_layers(&env.root.join("config.yml"), env.vocabulary)
        .map_err(|error| config_stop(&error))?;

    // an owner layer applies by the repo's registered remote, which lives in repos.toml
    let owner = ob_env::repos::owner_of(env, layers.to_json(), repo)
        .ok_or_else(|| Stop::Refuse("repos.toml could not be read".to_owned()))?;

    load_config_file(
        &dir.join("overbridge.yml"),
        Some(repo),
        &layers,
        owner.as_deref(),
    )
    .map_err(|error| config_stop(&error))
}

fn config_stop(error: &ConfigError) -> Stop {
    Stop::Refuse(error.refusal())
}

pub use ob_devshell as shell;

#[cfg(test)]
#[path = "args_tests.rs"]
mod tests;
