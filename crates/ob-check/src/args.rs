//! `ob check`: parse the arguments, find the workspace and repo, and enter the repo's dev shell, as
//! `src/main.ts` (the `check` case), `src/commands.ts` (`enterDir`, `checkRepo`, `inRepoShell`) and `src/shell.ts` do.
//!
//! Whatever TypeScript derives more from than this reads is [`Parse::Fallback`] or [`Stop::Fallback`]: the caller then runs the
//! TypeScript CLI with the same arguments. A refusal carries the exact text TypeScript fails with.

use std::path::{Component, Path, PathBuf};

use ob_cli::Env;
use ob_config::{ConfigError, Json, load_config_file, load_root_layers};

/// What the arguments after `check` ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parse {
    /// A plain `check [repo] -- <cmd>`.
    Run(Box<Parsed>),
    /// A flag or shape TypeScript owns: run the TypeScript CLI.
    Fallback,
    /// TypeScript fails with this text (exit 1).
    Refuse(String),
}

/// A plain check's arguments.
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
}

/// The `usage` text of `src/main.ts`, appended to most refusals.
pub const USAGE: &str = "usage: overbridge check [repo] [--ws name] [--dir path] [--timeout-seconds n] [--force] [--fresh] [--quiet] [--tail n] [--grep re] -- <cmd>...\n       overbridge check [repo] --graph-build <target> [-p a,b] [--only] [--affected [--base ref]]\n       overbridge check [repo] --changed [--base ref] [--targets lint,typecheck,test]\n       overbridge check [repo] --assertions [--base ref]\n       overbridge check [repo] --pre-commit [--base ref] [--force]";

/// Compile a `--grep` source with JavaScript regular expression semantics.
///
/// # Errors
/// The text TypeScript fails with, usage included.
pub fn compile_grep(source: &str) -> Result<regress::Regex, String> {
    regress::Regex::new(source)
        .ok()
        .ok_or_else(|| format!("--grep expects a regular expression (got '{source}')\n{USAGE}"))
}

const BOOLEANS: [&str; 3] = ["force", "fresh", "quiet"];

const STRINGS: [&str; 5] = ["ws", "dir", "timeout-seconds", "tail", "grep"];

#[derive(Default)]
struct Flags {
    ws: Option<String>,
    dir: Option<String>,
    timeout: Option<String>,
    tail: Option<String>,
    grep: Option<String>,
    force: bool,
    fresh: bool,
    quiet: bool,
    positionals: Vec<String>,
}

/// Read what `parseArgs` (strict, positionals allowed) would, or None where it would throw or the option is not ours.
fn read_flags(args: &[String]) -> Option<Flags> {
    let mut flags = Flags::default();
    let mut iter = args.iter();

    while let Some(arg) = iter.next() {
        let Some(long) = arg.strip_prefix("--") else {
            if arg.len() > 1 && arg.starts_with('-') {
                return None;
            }
            flags.positionals.push(arg.clone());
            continue;
        };
        let (name, inline) = match long.split_once('=') {
            Some((total, val)) => (total, Some(val.to_owned())),
            None => (long, None),
        };

        if BOOLEANS.contains(&name) {
            inline.is_none().then_some(())?;
            match name {
                "force" => flags.force = true,
                "fresh" => flags.fresh = true,
                _ => flags.quiet = true,
            }
        } else if STRINGS.contains(&name) {
            let value = match inline {
                Some(val) => val,
                None => iter.next().filter(|val| !is_option_like(val))?.clone(),
            };
            let slot = match name {
                "ws" => &mut flags.ws,
                "dir" => &mut flags.dir,
                "timeout-seconds" => &mut flags.timeout,
                "tail" => &mut flags.tail,
                _ => &mut flags.grep,
            };
            *slot = Some(value);
        } else {
            return None;
        }
    }

    Some(flags)
}

/// A value `parseArgs` refuses as an option's argument without `=`.
fn is_option_like(value: &str) -> bool {
    value.len() > 1 && value.starts_with('-')
}

/// What `Number(text)` is, when it matters here.
#[derive(Debug, PartialEq, Eq)]
enum Num {
    Int(i64),
    /// An integer too large to hold exactly.
    Huge,
    /// NaN, a fraction or an infinity: `Number.isInteger` says no.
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

/// `StrDecimalLiteral` without `Infinity`: an optional sign, digits with an optional fraction, an optional exponent.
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
fn positive(text: &str) -> Result<Option<u64>, ()> {
    match js_number(text) {
        Num::Int(total) if total >= 1 => Ok(u64::try_from(total).ok()),
        Num::Huge => Ok(None),
        Num::Int(_) | Num::NotInt => Err(()),
    }
}

/// Parse the arguments after `check`.
pub fn parse(args: &[String]) -> Parse {
    let cut = args.iter().position(|left| left == "--");
    let before = cut.map_or(args, |ch| args.get(..ch).unwrap_or(args));
    let Some(flags) = read_flags(before) else {
        return Parse::Fallback;
    };

    let tail = match flags.tail.as_deref().map(positive) {
        None => None,
        Some(Ok(Some(total))) => Some(total),
        Some(Ok(None)) => return Parse::Fallback,
        Some(Err(())) => {
            let got = flags.tail.as_deref().unwrap_or_default();

            return Parse::Refuse(format!(
                "--tail expects a whole number of lines above 0 (got '{got}')\n{USAGE}"
            ));
        }
    };

    if let Some(source) = &flags.grep
        && let Err(text) = compile_grep(source)
    {
        return Parse::Refuse(text);
    }
    let command = cut
        .and_then(|ch| args.get(ch.saturating_add(1)..))
        .unwrap_or_default();

    if flags.positionals.len() > 1 || cut.is_none() || command.is_empty() {
        return Parse::Refuse(USAGE.to_owned());
    }
    let timeout_seconds = match flags.timeout.as_deref().map(positive) {
        None => None,
        Some(Ok(Some(total))) => Some(total),
        Some(Ok(None)) => return Parse::Fallback,
        Some(Err(())) => {
            let got = flags.timeout.as_deref().unwrap_or_default();

            return Parse::Refuse(format!(
                "--timeout-seconds expects a whole number of seconds above 0 (got '{got}')\n{USAGE}"
            ));
        }
    };

    Parse::Run(Box::new(Parsed {
        repo: flags.positionals.into_iter().next(),
        ws: flags.ws,
        dir: flags.dir,
        timeout_seconds,
        force: flags.force,
        fresh: flags.fresh,
        quiet: flags.quiet,
        tail,
        grep: flags.grep,
        command: command.to_vec(),
    }))
}

/// The `usage` text of `overbridge shell` in `src/main.ts`.
pub const SHELL_USAGE: &str = "usage: overbridge shell <repo> [--ws name] [--dir path] -- <cmd>...";

/// Parse the arguments after `shell`.
///
/// The result is a [`Parsed`] with only the repo, `--ws`, `--dir` and the command set; an option `shell` does not take is
/// TypeScript's to word.
#[must_use]
pub fn parse_shell(args: &[String]) -> Parse {
    let cut = args.iter().position(|left| left == "--");
    let before = cut.map_or(args, |at| args.get(..at).unwrap_or(args));
    let Some(flags) = read_flags(before) else {
        return Parse::Fallback;
    };

    if flags.force
        || flags.fresh
        || flags.quiet
        || flags.timeout.is_some()
        || flags.tail.is_some()
        || flags.grep.is_some()
    {
        return Parse::Fallback;
    }
    let command = cut
        .and_then(|at| args.get(at.saturating_add(1)..))
        .unwrap_or_default();

    if flags.positionals.len() != 1 || cut.is_none() || command.is_empty() {
        return Parse::Refuse(SHELL_USAGE.to_owned());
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
        command: command.to_vec(),
    }))
}

/// Why a command stops before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// Native code cannot judge this input: run the TypeScript CLI.
    Fallback,
    /// TypeScript fails with this text (exit 1).
    Refuse(String),
}

fn refuse<Elem>(text: impl Into<String>) -> Result<Elem, Stop> {
    Err(Stop::Refuse(text.into()))
}

/// `path.resolve(base, p)` for an absolute `base`, without touching the disk.
fn resolve(base: &Path, pred: &Path) -> PathBuf {
    let mut out = PathBuf::new();

    for ch in base.join(pred).components() {
        match ch {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other @ (Component::Prefix(_) | Component::RootDir | Component::Normal(_)) => {
                out.push(other);
            }
        }
    }

    out
}

/// `path.join(a, b)`: unlike `Path::join`, an absolute `b` is appended.
fn js_join(left: &Path, right: &str) -> PathBuf {
    resolve(left, Path::new(right.trim_start_matches('/')))
}

/// `path.relative(from, to)` for absolute, normalised paths.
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

/// `isInside` of `src/paths.ts`, quirks included: a first segment starting with `..` counts as outside.
fn is_inside(child: &Path, parent: &Path) -> bool {
    let rel = js_relative(parent, child);

    rel.is_empty() || !rel.starts_with("..")
}

/// `repoOf` of `src/paths.ts`: the second folder under the root, unless either is hidden.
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

const OBJECT_PROTOTYPE: [&str; 12] = [
    "__proto__",
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

/// A key JavaScript treats as an array index, so it moves ahead of the others in an object.
fn is_index(key_k: &str) -> bool {
    !key_k.is_empty()
        && key_k.bytes().all(|right| right.is_ascii_digit())
        && (key_k == "0" || !key_k.starts_with('0'))
        && key_k.parse::<u32>().is_ok_and(|total| total != u32::MAX)
}

/// The workspace `ws` of the state file and the repos it holds, in the order TypeScript lists them.
fn workspace_repos(env: &Env, ws: &str) -> Result<Vec<String>, Stop> {
    let meta = env.meta();
    let state: Json = match std::fs::read_to_string(meta.join("state.json")) {
        Ok(text) => serde_json::from_str(&text).ok().ok_or(Stop::Fallback)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && meta.is_dir() => {
            serde_json::json!({ "version": 1, "workspaces": {} })
        }
        Err(_) => return Err(Stop::Fallback),
    };
    let workspaces = state
        .get("workspaces")
        .and_then(Json::as_object)
        .ok_or(Stop::Fallback)?;
    let Some(workspace) = workspaces.get(ws) else {
        if OBJECT_PROTOTYPE.contains(&ws) {
            return Err(Stop::Fallback);
        }

        return refuse(format!("no workspace '{ws}'"));
    };
    let repos = workspace
        .get("repos")
        .and_then(Json::as_object)
        .ok_or(Stop::Fallback)?;

    if repos.keys().any(|key_k| is_index(key_k)) {
        return Err(Stop::Fallback);
    }

    Ok(repos.keys().cloned().collect())
}

/// Where a check runs, before the repo's config is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub ws: String,
    pub repo: String,
    /// Every repo of the workspace.
    pub repos: Vec<String>,
    /// The working folder, moved by `--dir`.
    pub cwd: PathBuf,
}

fn worktree(env: &Env, ws: &str, repo: &str) -> PathBuf {
    resolve(&env.root, &Path::new(ws).join(repo))
}

/// `requireWs`, `enterDir` (when `--dir` is given) and `checkRepo`, in that order.
///
/// # Errors
/// [`Stop::Refuse`] with TypeScript's text, or [`Stop::Fallback`].
pub fn locate(env: &Env, parsed: &Parsed) -> Result<Located, Stop> {
    let ws = parsed
        .ws
        .clone()
        .or_else(|| env.name.clone())
        .filter(|writer| !writer.is_empty());
    let Some(ws) = ws else {
        return refuse("not inside a workspace; cd into one or pass --ws <name>");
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
            "--dir {dir} resolves to {}, outside {whose}: give a folder inside the repo, relative to its worktree (--dir libs/ui)",
            target.display()
        ));
    }

    if !target.is_dir() {
        return refuse(format!(
            "--dir {dir}: no folder at {}; give a folder relative to the repo's worktree (--dir libs/ui)",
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
    /// The repo's worktree.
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
}

/// `inRepoShell` up to the shell: the membership check, the worktree and the repo's config with the root layers.
///
/// # Errors
/// [`Stop::Refuse`] with TypeScript's text, or [`Stop::Fallback`] for what native code does not judge.
pub fn load(env: &Env, located: &Located) -> Result<Target, Stop> {
    let Located {
        ws,
        repo,
        repos,
        cwd,
    } = located;

    if !repos.contains(repo) {
        if OBJECT_PROTOTYPE.contains(&repo.as_str()) {
            return Err(Stop::Fallback);
        }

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

fn repo_config(env: &Env, dir: &Path, repo: &str) -> Result<Json, Stop> {
    let layers = load_root_layers(&env.root.join("config.yml")).map_err(config_stop)?;

    // an owner layer applies by the repo's registered remote, which lives in repos.toml
    if layers
        .to_json()
        .get("owners")
        .and_then(Json::as_object)
        .is_none_or(|opt| !opt.is_empty())
    {
        return Err(Stop::Fallback);
    }

    load_config_file(&dir.join("overbridge.yml"), Some(repo), &layers, None).map_err(config_stop)
}

fn config_stop(error: ConfigError) -> Stop {
    match error {
        ConfigError::Rejected(text) => Stop::Refuse(text),
        ConfigError::Yaml(_) | ConfigError::Io(_) | ConfigError::Defer(_) => Stop::Fallback,
    }
}

/// `src/shell.ts`: the dev shell a repo's commands run in.
pub mod shell {
    use std::collections::HashMap;
    use std::hash::BuildHasher;
    use std::path::{Path, PathBuf};
    use std::process::Stdio;

    use ob_config::Json;
    use ob_shellview::js;
    use serde_json::{Map, Value};
    use sha2::{Digest as _, Sha256};

    use super::{Stop, js_join};

    /// How to enter a repo's dev shell: the `shell` block of its config.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Spec {
        /// A command prefix; the command to run is appended.
        pub enter: String,
        /// A command printing the dev env as `env -0` does; the env is cached and the command runs directly with it.
        pub env: Option<String>,
        /// Repo-relative files whose contents key the cached env.
        pub key: Vec<String>,
    }

    impl Spec {
        /// The spec in a resolved config, if it has one.
        pub fn from_config(config: &Json) -> Option<Self> {
            let spec = config.get("shell")?.as_object()?;
            let text = |key_k: &str| spec.get(key_k).and_then(Value::as_str).map(str::to_owned);

            Some(Self {
                enter: text("enter")?,
                env: text("env"),
                key: spec
                    .get("key")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
            })
        }
    }

    /// Variables as a JavaScript object lists them.
    pub type EnvVars = Vec<(String, String)>;

    /// A command ready to spawn: where, with what env.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Invocation {
        pub cmd: Vec<String>,
        pub cwd: PathBuf,
        /// Overlaid on the caller's env.
        pub env: EnvVars,
        /// A file the command's stdout goes to, in place of this process's own.
        pub stdout: Option<PathBuf>,
    }

    /// What the shell lookup touches, injected so tests need no shell, disk or `PATH`.
    pub trait Deps {
        /// Run the spec's `env` command in `dir`; its stdout, or the text TypeScript fails with.
        ///
        /// # Errors
        ///
        /// Returns the text TypeScript fails with when the command cannot run or exits unsuccessfully.
        fn capture(&self, command: &str, dir: &Path) -> Result<String, String>;
        fn read(&self, file: &Path) -> Option<String>;
        /// Write `text` to `file` through a temp file and a rename, creating its folder.
        ///
        /// # Errors
        ///
        /// Returns the I/O error when the folder, the temp file or the rename fails.
        fn store(&self, file: &Path, text: &str) -> std::io::Result<()>;
        fn cache_dir(&self) -> PathBuf;
        /// The env a capture is diffed against.
        fn base(&self) -> HashMap<String, String>;
        /// Whether `command` is on `PATH`.
        fn has(&self, command: &str) -> bool;
        fn warn(&self, msg: &str);
    }

    /// Parse NUL-separated `KEY=VALUE` pairs, as `env -0` prints them. Entries without a key are dropped.
    #[must_use]
    pub fn parse_env0(text: &str) -> EnvVars {
        js_order(text.split('\0').filter_map(|entry| {
            let (key_k, val) = entry.split_once('=')?;

            (!key_k.is_empty()).then(|| (key_k.to_owned(), val.to_owned()))
        }))
    }

    /// `Object.fromEntries` order: a repeated key keeps its first place and its last value, and index-like keys come first, ascending.
    fn js_order(entries: impl IntoIterator<Item = (String, String)>) -> EnvVars {
        let mut out: EnvVars = Vec::new();

        for (key_k, val) in entries {
            match out.iter_mut().find(|(total, _)| *total == key_k) {
                Some(slot) => slot.1 = val,
                None => out.push((key_k, val)),
            }
        }
        let (mut indexed, named): (EnvVars, EnvVars) = out
            .into_iter()
            .partition(|(key_k, _)| super::is_index(key_k));
        indexed.sort_by_key(|(key_k, _)| key_k.parse::<u32>().unwrap_or(0));
        indexed.extend(named);

        indexed
    }

    /// The env a cache file holds: a mapping of strings, or None when the file is anything else.
    fn parse_cached_env(text: &str) -> Option<EnvVars> {
        let parsed: Value = serde_json::from_str(text).ok()?;
        let entries: Option<EnvVars> = parsed
            .as_object()?
            .iter()
            .map(|(key_k, val)| Some((key_k.clone(), val.as_str()?.to_owned())))
            .collect();

        entries.map(js_order)
    }

    /// Set by whichever shell ran the capture, not by the dev env.
    const SESSION_VARS: [&str; 4] = ["PWD", "OLDPWD", "SHLVL", "_"];

    /// The variables of `after` that are new or changed against `before`, minus the capturing shell's own.
    pub fn env_diff<Source: BuildHasher>(
        before: &HashMap<String, String, Source>,
        after: EnvVars,
    ) -> EnvVars {
        after
            .into_iter()
            .filter(|(key_k, val)| {
                before.get(key_k) != Some(val) && !SESSION_VARS.contains(&key_k.as_str())
            })
            .collect()
    }

    /// The cache key for a repo's resolved env: the worktree, the shell config and the contents of every `key`
    /// file (a missing file hashes as absent, so creating it invalidates too).
    pub fn cache_key(dir: &Path, spec: &Spec, read: &dyn Fn(&Path) -> Option<String>) -> String {
        let mut handle = Sha256::new();
        let head = serde_json::json!([dir.to_string_lossy(), spec.enter, spec.env]);
        handle.update(head.to_string().as_bytes());

        for file in &spec.key {
            let body = read(&js_join(dir, file)).unwrap_or_else(|| "\0missing".to_owned());
            handle.update(format!("\0{file}\0{body}").as_bytes());
        }
        handle
            .finalize()
            .iter()
            .flat_map(|right| [right >> 4, right & 15])
            .filter_map(|total| char::from_digit(u32::from(total), 16))
            .take(16)
            .collect()
    }

    /// The resolved dev env of `repo` in worktree `dir`: from the cache when the key files are unchanged,
    /// else captured with `spec.env` and stored. Only variables that differ from the caller's env are kept.
    ///
    /// # Errors
    /// A failed capture refuses with TypeScript's text; a cache that cannot be written is left to TypeScript.
    pub fn resolve_env(
        repo: &str,
        dir: &Path,
        spec: &Spec,
        deps: &dyn Deps,
    ) -> Result<EnvVars, Stop> {
        let Some(command) = spec.env.as_deref().filter(|error| !error.is_empty()) else {
            return Ok(Vec::new());
        };
        let key = cache_key(dir, spec, &|func| deps.read(func));
        let file = deps.cache_dir().join(format!("{repo}-{key}.json"));

        if let Some(cached) = deps.read(&file).as_deref().and_then(parse_cached_env) {
            return Ok(cached);
        }
        let captured = deps.capture(command, dir).map_err(Stop::Refuse)?;
        let env = env_diff(&deps.base(), parse_env0(&captured));
        let json: Map<String, Value> = env
            .iter()
            .map(|(key_k, val)| (key_k.clone(), Value::String(val.clone())))
            .collect();
        deps.store(&file, &Value::Object(json).to_string())
            .ok()
            .ok_or(Stop::Fallback)?;

        Ok(env)
    }

    /// Shell keywords, builtins and `env`: always there, so a command starting with one is not checked.
    const SHELL_WORDS: [&str; 16] = [
        "if", "case", "for", "while", "until", "{", "(", "!", ".", "source", "exec", "command",
        "eval", "env", "test", "[",
    ];

    /// The program a shell command starts, skipping leading `VAR=value` assignments; None when it starts with
    /// a shell keyword or builtin, or is empty.
    #[must_use]
    pub fn leading_program(command: &str) -> Option<&str> {
        let word = js::words(command).find(|writer| !is_assignment(writer))?;

        (!SHELL_WORDS.contains(&word)).then_some(word)
    }

    fn is_assignment(word: &str) -> bool {
        let Some((name, _)) = word.split_once('=') else {
            return false;
        };
        let mut chars = name.chars();

        chars
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
            && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    }

    /// Run `inner` through `enter`, in `cwd`: the prefix runs where the repo's config lives, then the command moves to `cwd`.
    fn through(enter: &str, dir: &Path, cwd: &Path, inner: &[String]) -> Invocation {
        let script = format!("{enter} sh -c 'cd \"$1\" && shift && exec \"$@\"' sh \"$@\"");
        let cmd = [
            "sh".to_owned(),
            "-c".to_owned(),
            script,
            "overbridge-shell".to_owned(),
            cwd.to_string_lossy().into_owned(),
        ]
        .into_iter()
        .chain(inner.iter().cloned())
        .collect();

        Invocation {
            cmd,
            cwd: dir.to_path_buf(),
            env: Vec::new(),
            stdout: None,
        }
    }

    /// How to run `plain`, the command as it runs with no dev shell, inside the repo's dev shell.
    ///
    /// With a cached env the command runs directly with
    /// it; otherwise it goes through the `enter` prefix. No spec means the command runs as it is, and so does a
    /// shell whose program (nix, direnv, ...) is not on `PATH`, with a warning: the repo's tools may still be there.
    ///
    /// # Errors
    /// As [`resolve_env`].
    pub fn invocation(
        repo: &str,
        dir: &Path,
        spec: Option<&Spec>,
        plain: Invocation,
        deps: &dyn Deps,
    ) -> Result<Invocation, Stop> {
        let Some(spec) = spec else {
            return Ok(plain);
        };
        let driver = spec
            .env
            .as_deref()
            .filter(|error| !error.is_empty())
            .unwrap_or(&spec.enter);

        if let Some(program) = leading_program(driver)
            && !deps.has(program)
        {
            deps.warn(&format!(
                "{program} not on PATH; running without {repo}'s dev shell"
            ));

            return Ok(plain);
        }

        if spec.env.as_deref().is_some_and(|error| !error.is_empty()) {
            return Ok(Invocation {
                env: resolve_env(repo, dir, spec, deps)?,
                ..plain
            });
        }

        Ok(through(&spec.enter, dir, &plain.cwd, &plain.cmd))
    }

    /// The real shell, disk and `PATH`; `warn` is where a warning goes.
    #[derive(Debug, Clone, Copy)]
    pub struct System {
        pub warn: fn(&str),
    }

    impl Deps for System {
        fn capture(&self, command: &str, dir: &Path) -> Result<String, String> {
            let failed =
                |why: &str| format!("shell.env `{command}` failed in {}:\n{why}", dir.display());
            let out = std::process::Command::new("sh")
                .args(["-c", command])
                .current_dir(dir)
                .stdin(Stdio::null())
                .output()
                .map_err(|error| failed(&error.to_string()))?;

            if !out.status.success() {
                return Err(failed(js::trim(&String::from_utf8_lossy(&out.stderr))));
            }

            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        }

        fn read(&self, file: &Path) -> Option<String> {
            std::fs::read(file)
                .ok()
                .map(|right| String::from_utf8_lossy(&right).into_owned())
        }

        fn store(&self, file: &Path, text: &str) -> std::io::Result<()> {
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent)?;
            }
            ob_fs::write_atomic(file, text.as_bytes()).map_err(Into::into)
        }

        fn cache_dir(&self) -> PathBuf {
            let var = |key_k: &str| std::env::var(key_k).ok().filter(|val| !val.is_empty());
            let base = var("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .or_else(|| var("HOME").map(|handle| PathBuf::from(handle).join(".cache")))
                .unwrap_or_default();

            base.join("overbridge").join("shell")
        }

        fn base(&self) -> HashMap<String, String> {
            std::env::vars().collect()
        }

        fn has(&self, command: &str) -> bool {
            use std::os::unix::fs::PermissionsExt as _;

            let runnable = |pred: &Path| {
                pred.metadata()
                    .is_ok_and(|map_m| map_m.is_file() && map_m.permissions().mode() & 0o111 != 0)
            };

            if command.contains('/') {
                return runnable(Path::new(command));
            }

            std::env::var_os("PATH").is_some_and(|path| {
                std::env::split_paths(&path).any(|data| runnable(&data.join(command)))
            })
        }

        fn warn(&self, msg: &str) {
            (self.warn)(msg);
        }
    }
}

#[cfg(test)]
#[path = "args_tests.rs"]
mod tests;
