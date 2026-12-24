//! The dev shell a repo's commands run in, and the paths and refusals it shares with `overbridge check`.

use std::collections::HashMap;
use std::hash::BuildHasher;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;

use ob_config::Json;
use ob_shellview::js;
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};

/// The `shell` block of a repo config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    /// The command to run is appended.
    pub enter: String,
    /// Prints the dev env as `env -0` does; the env is cached and the command runs directly with it.
    pub env: Option<String>,
    /// Repo-relative files whose contents key the cached env.
    pub key: Vec<String>,
}

impl Spec {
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

/// In the order a JavaScript object lists them.
pub type EnvVars = Vec<(String, String)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    pub cmd: Vec<String>,
    pub cwd: PathBuf,
    /// Overlaid on the caller's env.
    pub env: EnvVars,
    /// Takes the command's stdout in place of this process's own.
    pub stdout: Option<PathBuf>,
}

/// Injected so tests need no shell, disk or `PATH`.
pub trait Deps {
    /// Returns stdout.
    ///
    /// # Errors
    ///
    /// Returns a [`CaptureError`] when the command cannot run or exits unsuccessfully.
    fn capture(&self, command: &str, dir: &Path) -> Result<String, CaptureError>;
    fn read(&self, file: &Path) -> Option<String>;
    /// Writes through a temp file and a rename, creating the folder.
    ///
    /// # Errors
    ///
    /// Returns the I/O error when the folder, the temp file or the rename fails.
    fn store(&self, file: &Path, text: &str) -> std::io::Result<()>;
    fn cache_dir(&self) -> PathBuf;
    /// The env a capture is diffed against.
    fn base(&self) -> HashMap<String, String>;
    fn has(&self, command: &str) -> bool;
    fn warn(&self, msg: &str);
}

/// As `env -0` prints them; entries without a key are dropped.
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
    let (mut indexed, named): (EnvVars, EnvVars) =
        out.into_iter().partition(|(key_k, _)| is_index(key_k));
    indexed.sort_by_key(|(key_k, _)| key_k.parse::<u32>().unwrap_or(0));
    indexed.extend(named);

    indexed
}

/// None when the file is not a mapping of strings.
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

/// New or changed variables, minus the capturing shell's own.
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

/// A missing `key` file hashes as absent, so creating it invalidates too.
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

/// Cached while the key files are unchanged; only variables that differ from the caller's env are kept.
///
/// # Errors
/// A failed capture refuses with its message; a cache that cannot be written is ignored.
pub fn resolve_env(repo: &str, dir: &Path, spec: &Spec, deps: &dyn Deps) -> Result<EnvVars, Stop> {
    let Some(command) = spec.env.as_deref().filter(|error| !error.is_empty()) else {
        return Ok(Vec::new());
    };
    let key = cache_key(dir, spec, &|func| deps.read(func));
    let file = deps.cache_dir().join(format!("{repo}-{key}.json"));

    if let Some(cached) = deps.read(&file).as_deref().and_then(parse_cached_env) {
        return Ok(cached);
    }
    let captured = deps
        .capture(command, dir)
        .map_err(|err| Stop::Refuse(err.to_string()))?;
    let env = env_diff(&deps.base(), parse_env0(&captured));
    let json: Map<String, Value> = env
        .iter()
        .map(|(key_k, val)| (key_k.clone(), Value::String(val.clone())))
        .collect();
    // a cache that cannot be written only costs the next run another capture
    drop(deps.store(&file, &Value::Object(json).to_string()));

    Ok(env)
}

/// Always there, so a command starting with one is not checked.
const SHELL_WORDS: [&str; 16] = [
    "if", "case", "for", "while", "until", "{", "(", "!", ".", "source", "exec", "command", "eval",
    "env", "test", "[",
];

/// Skips leading `VAR=value` assignments; None for a shell keyword or builtin, or an empty command.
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

/// The `enter` prefix runs where the repo's config lives, then the command moves to `cwd`.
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

/// `plain` is the command as run with no dev shell. With a cached env it runs directly with it, else through `enter`.
///
/// It runs as it is with no spec, and, with a warning, when the shell's program (nix, direnv, ...) is not on `PATH`: the repo's tools may still be there.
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

/// `warn` is where a warning goes.
#[derive(Debug, Clone, Copy)]
pub struct System {
    pub warn: fn(&str),
}

impl Deps for System {
    fn capture(&self, command: &str, dir: &Path) -> Result<String, CaptureError> {
        let failed = |reason: &str| CaptureError::new(command, dir, reason);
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// The command fails with this text (exit 1).
    Refuse(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("shell.env `{command}` failed in {dir}:\n{reason}")]
pub struct CaptureError {
    pub command: Box<str>,
    pub dir: Box<str>,
    /// The spawn error, or the command's stderr.
    pub reason: Box<str>,
}

impl CaptureError {
    #[must_use]
    pub fn new(command: &str, dir: &Path, reason: &str) -> Self {
        Self {
            command: command.into(),
            dir: dir.display().to_string().into(),
            reason: reason.into(),
        }
    }
}

/// `path.resolve(base, p)` for an absolute `base`, without touching the disk.
#[must_use]
pub fn resolve(base: &Path, pred: &Path) -> PathBuf {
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
#[must_use]
pub fn js_join(left: &Path, right: &str) -> PathBuf {
    resolve(left, Path::new(right.trim_start_matches('/')))
}

/// Such a key moves ahead of the others in a JavaScript object.
#[must_use]
pub fn is_index(key_k: &str) -> bool {
    !key_k.is_empty()
        && key_k.bytes().all(|right| right.is_ascii_digit())
        && (key_k == "0" || !key_k.starts_with('0'))
        && key_k.parse::<u32>().is_ok_and(|total| total != u32::MAX)
}
