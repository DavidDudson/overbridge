//! `overbridge request` in Rust: an agent asks for one command it may not run itself, the user decides, and the result comes back.
//!
//! Every shape of the command line is answered here: a refusal is worded as `overbridge: <message>` on stderr with exit 1, a config that cannot be
//! read as `ob config root` words it, and a flag the TypeScript parser (`util.parseArgs`) refuses as it words it.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

use std::io::{IsTerminal as _, Write};
use std::path::Path;

use ob_cli::Env;
use ob_fs::{Pace as _, SystemPace};
use ob_proc::under_agent;

use crate::error::CommandError;

mod cmd;
mod decide;
mod error;
mod history;
mod outcome;
mod pane;
mod redact;
#[cfg(test)]
mod replay;
mod reply;

pub use reply::{DaemonDecision, Remote};
mod run;
mod store;
mod submit;
mod view;

/// The commands this crate serves: leading words of `overbridge request`.
pub const ROUTES: &[&[&str]] = &[&["request"], &["requests"]];

/// The two output streams of a command.
pub struct Io<'a> {
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

impl std::fmt::Debug for Io<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Io").finish_non_exhaustive()
    }
}

fn epoch_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}

/// Whether `ws` is an admin workspace; a state file that cannot be read counts as one, so a doubt refuses.
fn is_admin(meta: &Path, ws: Option<&str>) -> bool {
    let Some(ws) = ws else {
        return false;
    };
    let text = match std::fs::read_to_string(meta.join("state.json")) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };

    serde_json::from_str::<serde_json::Value>(&text).map_or(true, |state| {
        state
            .get("workspaces")
            .and_then(|all| all.get(ws))
            .is_some_and(|found| found.get("admin").is_some())
    })
}

/// The first folder of `dir` under `root`, unless it is hidden.
fn folder_workspace(root: &Path, dir: &Path) -> Option<String> {
    let rel = dir.strip_prefix(root).ok()?;
    let first = rel.components().next()?.as_os_str().to_str()?.to_owned();

    (!first.starts_with('.')).then_some(first)
}

/// The workspace this process is in: `OVERBRIDGE_NAME` must agree with the folder, so a name set by hand cannot speak for another workspace.
fn bound_workspace(env: &Env) -> Option<String> {
    let by_folder = folder_workspace(&env.root, &env.cwd);

    match (&env.name, by_folder) {
        (Some(named), Some(folder)) if *named != folder => None,
        (named, _) => named.clone(),
    }
}

/// The root config's `request` block, or the message of the config that cannot be read.
fn request_config(env: &Env) -> Result<serde_json::Value, CommandError> {
    let layers = ob_config::load_root_layers(&env.root.join("config.yml"))?;

    Ok(layers
        .to_json()
        .get("request")
        .cloned()
        .unwrap_or(serde_json::Value::Null))
}

/// A whole-number setting of the `request` block, or its default.
fn setting(config: &serde_json::Value, key: &str, default: i64) -> i64 {
    config
        .get(key)
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(default)
}

/// Show `question` and read one line: only `y` agrees.
fn ask(question: &str) -> bool {
    let mut out = std::io::stdout();

    write!(out, "{question}").unwrap_or_default();
    out.flush().unwrap_or_default();
    let mut answer = String::new();

    std::io::stdin().read_line(&mut answer).unwrap_or_default();

    answer.trim().eq_ignore_ascii_case("y")
}

/// Run `overbridge request <words>`: the exit code.
pub fn run(env: &Env, words: &[String], io: &mut Io<'_>) -> i32 {
    match run_words(env, words, io) {
        Ok(code) => code,
        Err(message) => {
            // a closed stderr cannot be reported anywhere
            writeln!(io.err, "overbridge: {message}").unwrap_or_default();

            1
        }
    }
}

/// Build the facts a command reads (the root config's `request` block, the clock, the runner) and hand them to `body`.
fn with_facts<T>(
    env: &Env,
    remote: Option<Remote<'_>>,
    body: impl FnOnce(&reply::Facts<'_>) -> Result<T, CommandError>,
) -> Result<T, CommandError> {
    let meta = env.meta();
    let ws = bound_workspace(env);
    let sleep = |ms: i64| {
        SystemPace.pause(std::time::Duration::from_millis(
            u64::try_from(ms).unwrap_or_default(),
        ));
    };
    let confirm: &dyn Fn(&str) -> bool = &ask;
    let config = request_config(env)?;
    let root = env.root.to_string_lossy();
    let home = std::env::var("HOME").unwrap_or_default();
    let lookup = |name: &str| std::env::var(name).ok();
    let real = |path: &str| {
        ob_guard::paths::real_path(Path::new(path))
            .to_string_lossy()
            .into_owned()
    };
    let pass_env: Vec<String> = config
        .get("env")
        .and_then(serde_json::Value::as_array)
        .map_or_else(Vec::new, |names| {
            names
                .iter()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect()
        });
    let cwd = real(&env.cwd.to_string_lossy());
    let allow: Vec<Vec<String>> = config
        .get("allow")
        .and_then(serde_json::Value::as_array)
        .map_or_else(Vec::new, |argvs| {
            argvs
                .iter()
                .filter_map(|argv| {
                    argv.as_array()?
                        .iter()
                        .map(|word| word.as_str().map(str::to_owned))
                        .collect()
                })
                .collect()
        });
    let new_id = || {
        let mut bytes = [0_u8; 16];

        getrandom::fill(&mut bytes).unwrap_or_default();

        bytes
            .iter()
            .flat_map(|byte| [byte >> 4, byte & 0x0f])
            .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
            .collect::<String>()
    };
    let spawn: &dyn Fn(&run::ExecInput) -> store::Finished = &run::execute;
    let git_keys: &dyn Fn(&str, &str, &run::RequestEnv) -> Vec<String> = &run::local_config_keys;
    let runner = run::RunCtx {
        root: &root,
        meta: &meta,
        home: &home,
        env: &lookup,
        real: &real,
        pass_env: &pass_env,
        output_bytes: usize::try_from(setting(&config, "outputBytes", 65_536)).unwrap_or(65_536),
        grant_ms: setting(&config, "grantHours", 12).saturating_mul(store::HOUR_MS),
        cwd: &cwd,
        limits: store::Limits {
            max_pending: setting(&config, "maxPending", 3),
            expiry_ms: setting(&config, "expirySeconds", 600).saturating_mul(1000),
            max_per_hour: setting(&config, "maxPerHour", 20),
        },
        timeout_seconds: setting(&config, "timeoutSeconds", 120),
        allow: &allow,
        new_id: &new_id,
        exec: spawn,
        config_keys: git_keys,
    };
    let facts = reply::Facts {
        meta: &meta,
        ws: ws.as_deref(),
        now: &epoch_ms,
        sleep: &sleep,
        enabled: config
            .get("enabled")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or_default(),
        under_agent: under_agent(),
        admin: is_admin(&meta, ws.as_deref()),
        confirm: std::io::stdin().is_terminal().then_some(confirm),
        runner: &runner,
        remote,
    };
    body(&facts)
}

fn run_words(env: &Env, words: &[String], io: &mut Io<'_>) -> Result<i32, CommandError> {
    let args = words.get(1..).unwrap_or_default();

    with_facts(env, None, |facts| {
        let reply = cmd::route(args, facts)?;

        if !reply.text.is_empty() {
            // a closed stream cannot be reported anywhere
            let stream = if reply.code == 0 {
                &mut io.out
            } else {
                &mut io.err
            };

            writeln!(stream, "{}", reply.text).unwrap_or_default();
        }

        Ok(reply.code)
    })
}

/// Run `overbridge requests`: the inbox pane, over the same facts as the commands. A decision goes to `remote` when there is one and it can
/// take it. The exit code.
pub fn requests_pane(env: &Env, remote: Option<Remote<'_>>, io: &mut Io<'_>) -> i32 {
    match with_facts(env, remote, |facts| Ok(pane::run(facts, io))) {
        Ok(code) => code,
        Err(message) => {
            // a closed stderr cannot be reported anywhere
            writeln!(io.err, "overbridge: {message}").unwrap_or_default();

            1
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn run_in(root: &Path, words: &[&str]) -> (i32, String, String) {
        let env = Env {
            root: root.to_path_buf(),
            cwd: root.to_path_buf(),
            name: None,
        };
        let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(
            &env,
            &words,
            &mut Io {
                out: &mut out,
                err: &mut err,
            },
        );

        (
            code,
            String::from_utf8(out).expect("utf8"),
            String::from_utf8(err).expect("utf8"),
        )
    }

    #[test]
    fn a_config_that_cannot_be_read_fails_with_the_message_ob_config_prints() {
        let dir = tempfile::tempdir().expect("dir");

        std::fs::write(dir.path().join("config.yml"), "request: [\n").expect("config");

        let (code, out, err) = run_in(dir.path(), &["request", "ls"]);

        assert_eq!((code, out.as_str()), (1, ""));
        assert!(
            err.starts_with("overbridge: ") && err.contains("config.yml: invalid YAML: "),
            "{err}"
        );
    }

    #[test]
    fn a_refused_flag_fails_with_the_message_node_prints() {
        let dir = tempfile::tempdir().expect("dir");
        let (code, out, err) = run_in(dir.path(), &["request", "status", "abc", "--bogus"]);

        assert_eq!((code, out.as_str()), (1, ""));
        assert_eq!(
            err,
            "overbridge: Unknown option '--bogus'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--bogus\"\n"
        );
    }
}
