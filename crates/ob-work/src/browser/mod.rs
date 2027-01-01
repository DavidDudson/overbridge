//! `overbridge browser [open [<url>] | close | status | mcp] [--repo name] [--ws name] [--headless]`: the repo's
//! browser panel.
//!
//! `open` starts Chromium as `ob-browser` specifies (own process group, per-workspace profile, sandbox on, no
//! debugging port) and records its pid beside the apps'; `close` ends the group. With root `guard.browser-mcp` on,
//! `open` runs Chromium under `ob browser hold`, serving its debugging pipe on the workspace's own socket, and
//! `mcp` starts the `DevTools` server against it (see `hold_cmd`). Machine access goes through [`Machine`].

use std::path::{Path, PathBuf};

use ob_apps::{Procs as _, Record, apps_dir, read_record, record_path, write_record};
use ob_browser::{
    BrowserConfig, BrowserMode, Cdp, ChildProcess, Launch, Process as _, ProcessError, args,
    profile_dir, socket_path, user_socket_dir, window_class,
};
use ob_cli::Env;
use ob_config::{ConfigError, load_config_file, load_root_layers};
use serde_json::Value;

use crate::{Exit, Io};

mod hold_cmd;
#[cfg(test)]
mod tests;

/// The record's id under the workspace's apps folder: no app id starts with `@`.
const RECORD_ID: &str = "@browser";
/// The browser binary, overridden by this variable.
const PROGRAM_VAR: &str = "OVERBRIDGE_BROWSER_BIN";
const DEFAULT_PROGRAM: &str = "chromium";
const BLANK_PAGE: &str = "about:blank";

/// The machine the browser runs on.
pub(crate) trait Machine {
    fn alive(&self, pid: u32) -> bool;
    /// Starts `program` detached; its pid.
    fn spawn(&self, program: &str, args: &[String]) -> Result<u32, ProcessError>;
    /// Ends the group of `pid`.
    fn terminate(&self, pid: u32);
    fn now_ms(&self) -> u64;
    /// This program, which runs the pipe holder of an open browser.
    fn exe(&self) -> String;
    /// Where the sockets of the browsers' debugging pipes live.
    fn socket_dir(&self) -> PathBuf {
        user_socket_dir()
    }
}

pub(crate) struct System;

impl Machine for System {
    fn alive(&self, pid: u32) -> bool {
        ob_apps::System.alive(pid)
    }

    fn spawn(&self, program: &str, args: &[String]) -> Result<u32, ProcessError> {
        let mut process = ChildProcess::new(program.to_owned(), args.to_vec(), Vec::new());
        let pid = process.launch()?;

        process.release();

        Ok(pid)
    }

    fn terminate(&self, pid: u32) {
        ChildProcess::new(String::new(), Vec::new(), Vec::new()).terminate(pid);
    }

    fn exe(&self) -> String {
        std::env::current_exe().map_or_else(|_| "ob".to_owned(), |path| path.display().to_string())
    }

    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |span| {
                u64::try_from(span.as_millis()).unwrap_or(u64::MAX)
            })
    }
}

/// How a command stopped before it was done: the line printed after `overbridge: `.
#[derive(Debug)]
struct Fail(String);

/// What `browser` was asked to do.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Action<'a> {
    Open(&'a str),
    Close,
    Status,
    Mcp,
}

struct Args<'a> {
    action: Action<'a>,
    ws: Option<&'a str>,
    repo: Option<&'a str>,
    headless: bool,
}

fn parse<'a>(args: &[&'a str]) -> Option<Args<'a>> {
    let mut first = Args {
        action: Action::Status,
        ws: None,
        repo: None,
        headless: false,
    };
    let mut words = Vec::new();
    let mut it = args.iter().copied();

    while let Some(word) = it.next() {
        match word {
            "--ws" => first.ws = Some(it.next()?),
            "--repo" => first.repo = Some(it.next()?),
            "--headless" => first.headless = true,
            flag if flag.starts_with('-') => return None,
            text => words.push(text),
        }
    }

    first.action = match words.as_slice() {
        [] | ["status"] => Action::Status,
        ["close"] => Action::Close,
        ["mcp"] => Action::Mcp,
        ["open"] => Action::Open(BLANK_PAGE),
        ["open", url] => Action::Open(url),
        _ => return None,
    };

    Some(first)
}

/// What a run needs to know about its repo.
pub(crate) struct Target<'a> {
    pub env: &'a Env,
    pub ws: &'a str,
    pub repo: &'a str,
    pub config: BrowserConfig,
    pub program: &'a str,
    /// The root config's `guard.browser-mcp`: only then is the debugging pipe opened and served.
    pub drive: bool,
}

fn note(io: &mut Io<'_>, line: &str) {
    // a closed stderr loses a progress line, never the command
    writeln!(io.err, "{line}").unwrap_or_default();
}

fn live(machine: &dyn Machine, target: &Target<'_>) -> Option<Record> {
    read_record(&target.env.root, target.ws, target.repo, RECORD_ID)
        .filter(|record| machine.alive(record.pid))
}

fn open(
    machine: &dyn Machine,
    target: &Target<'_>,
    url: &str,
    headless: bool,
    io: &mut Io<'_>,
) -> Result<(), Fail> {
    if target.config.mode == BrowserMode::Off {
        return Err(Fail(format!(
            "the browser is off for {} (browser.mode: off in its overbridge.yml)",
            target.repo
        )));
    }

    if let Some(record) = live(machine, target) {
        note(
            io,
            &format!("the browser is already open (pid {})", record.pid),
        );

        return Ok(());
    }

    // the window holds its browser itself, with no record: taking the socket would cut it off
    if target.drive
        && let Ok(socket) = socket_path(&machine.socket_dir(), target.repo, target.ws)
        && ob_browser::connect(&socket).is_ok()
    {
        note(io, "the browser is already open in the window");

        return Ok(());
    }

    let profile = profile_dir(
        &target.env.meta(),
        target.config.profile,
        target.repo,
        target.ws,
    )
    .map_err(|error| Fail(error.to_string()))?;
    let class = window_class(target.ws).map_err(|error| Fail(error.to_string()))?;

    std::fs::create_dir_all(&profile)
        .map_err(|error| Fail(format!("{}: {error}", profile.display())))?;
    let list = args(&Launch {
        url,
        profile_dir: &profile,
        class: &class,
        headless,
        cdp: if target.drive { Cdp::Pipe } else { Cdp::Off },
    });
    let pid = if target.drive {
        let socket = socket_path(&machine.socket_dir(), target.repo, target.ws)
            .map_err(|error| Fail(error.to_string()))?;

        machine.spawn(
            &machine.exe(),
            &held_command(target.program, &socket, &list),
        )
    } else {
        machine.spawn(target.program, &list)
    }
    .map_err(|error| Fail(error.to_string()))?;

    std::fs::create_dir_all(apps_dir(&target.env.root, target.ws, target.repo))
        .map_err(|error| Fail(format!("cannot write the browser's record: {error}")))?;
    let record = Record {
        pid,
        port: None,
        started_at_ms: machine.now_ms(),
        by: None,
        preferred: None,
    };

    if !write_record(&target.env.root, target.ws, target.repo, RECORD_ID, &record) {
        machine.terminate(pid);

        return Err(Fail("cannot write the browser's record".to_owned()));
    }

    note(
        io,
        &format!(
            "opened the browser (pid {pid}); profile: {}",
            profile.display()
        ),
    );

    Ok(())
}

fn close(machine: &dyn Machine, target: &Target<'_>, io: &mut Io<'_>) {
    let path = record_path(&target.env.root, target.ws, target.repo, RECORD_ID);

    let record = live(machine, target);
    let socket = socket_path(&machine.socket_dir(), target.repo, target.ws).ok();
    // a socket that answers with no record is the window's browser, which only the window ends
    let held = record.is_none()
        && socket
            .as_deref()
            .is_some_and(|socket| ob_browser::connect(socket).is_ok());

    if let Some(socket) = socket.filter(|_| !held) {
        std::fs::remove_file(socket).unwrap_or_default();
    }

    match record {
        Some(record) => {
            machine.terminate(record.pid);
            note(io, &format!("closed the browser (pid {})", record.pid));
        }
        None if held => note(io, "the browser is open in the window, which closes it"),
        None => note(io, "the browser is not open"),
    }

    // a record of a dead browser goes too
    std::fs::remove_file(path).unwrap_or_default();
}

const fn mode_name(mode: BrowserMode) -> &'static str {
    match mode {
        BrowserMode::Auto => "auto",
        BrowserMode::Manual => "manual",
        BrowserMode::Off => "off",
    }
}

fn status(machine: &dyn Machine, target: &Target<'_>, io: &mut Io<'_>) {
    let state = live(machine, target).map_or_else(
        || "closed".to_owned(),
        |record| format!("open (pid {})", record.pid),
    );

    writeln!(
        io.out,
        "{}: {state} (mode {})",
        target.repo,
        mode_name(target.config.mode)
    )
    .unwrap_or_default();
}

/// Run one action against a resolved target.
pub(crate) fn exec(
    machine: &dyn Machine,
    target: &Target<'_>,
    action: &Action<'_>,
    headless: bool,
    io: &mut Io<'_>,
) -> Exit {
    let outcome = match action {
        Action::Open(url) => open(machine, target, url, headless, io),
        Action::Close => {
            close(machine, target, io);

            Ok(())
        }
        Action::Mcp => Err(Fail(
            "browser mcp starts the DevTools server and never reaches here".to_owned(),
        )),
        Action::Status => {
            status(machine, target, io);

            Ok(())
        }
    };

    match outcome {
        Ok(()) => Exit::Code(0),
        Err(Fail(msg)) => {
            writeln!(io.err, "overbridge: {msg}").unwrap_or_default();
            Exit::Code(1)
        }
    }
}

/// The repo the command is about: `--repo`, else the only repo of the workspace.
fn pick<'a>(repos: &'a [String], wanted: Option<&str>) -> Option<&'a String> {
    wanted.map_or_else(
        || match repos {
            [only] => Some(only),
            _ => None,
        },
        |name| repos.iter().find(|repo| repo.as_str() == name),
    )
}

fn judge(error: &ConfigError) -> Option<Fail> {
    if matches!(*error, ConfigError::Defer(_)) {
        None
    } else {
        Some(Fail(error.to_string()))
    }
}

/// `Err(None)` is a config this command cannot judge; `Err(Some)` is a config that is wrong.
fn config_of(env: &Env, ws: &str, repo: &str) -> Result<BrowserConfig, Option<Fail>> {
    let layers = load_root_layers(&env.root.join("config.yml"), env.vocabulary)
        .map_err(|error| judge(&error))?;
    let owner = ob_cli::repos::owner_of(env, layers.to_json(), repo).ok_or(None)?;
    let resolved = load_config_file(
        &env.root.join(ws).join(repo).join("overbridge.yml"),
        Some(repo),
        &layers,
        owner.as_deref(),
    )
    .map_err(|error| judge(&error))?;

    BrowserConfig::from_resolved(&resolved).map_err(|error| Some(Fail(error.to_string())))
}

fn repos_of(env: &Env, ws: &str) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(Path::new(&env.meta()).join("state.json")).ok()?;
    let state: Value = serde_json::from_str(&text).ok()?;
    let repos = state
        .get("workspaces")?
        .get(ws)?
        .get("repos")?
        .as_object()?;

    Some(repos.keys().cloned().collect())
}

/// Whether the root config's `guard.browser-mcp` lets an agent drive the panel.
fn browser_mcp_on(env: &Env) -> bool {
    load_root_layers(&env.root.join("config.yml"), env.vocabulary).is_ok_and(|layers| {
        layers
            .to_json()
            .pointer("/guard/browserMcp")
            .and_then(Value::as_bool)
            == Some(true)
    })
}

/// The holder's command line: it starts `program` with `list` and serves its debugging pipe on `socket`.
fn held_command(program: &str, socket: &Path, list: &[String]) -> Vec<String> {
    let mut held = vec![
        "browser".to_owned(),
        "hold".to_owned(),
        "--socket".to_owned(),
        socket.display().to_string(),
        "--".to_owned(),
        program.to_owned(),
    ];

    held.extend(list.iter().cloned());

    held
}

/// Run `browser` with `args` (the words after the command name).
pub(crate) fn run(env: &Env, machine: &dyn Machine, args: &[&str], io: &mut Io<'_>) -> Exit {
    match args.split_first() {
        Some((&"hold", rest)) => return hold_cmd::hold(rest, io),
        Some((&"attach", rest)) => return hold_cmd::attach(rest, io),
        _ => {}
    }

    let Some(first) = parse(args) else {
        return Exit::Fallback;
    };
    let Some(ws) = first.ws.map(str::to_owned).or_else(|| env.name.clone()) else {
        return Exit::Fallback;
    };
    let Some(repos) = repos_of(env, &ws) else {
        return Exit::Fallback;
    };
    let Some(repo) = pick(&repos, first.repo) else {
        writeln!(
            io.err,
            "overbridge: name the repo with --repo ({})",
            repos.join(", ")
        )
        .unwrap_or_default();

        return Exit::Code(1);
    };
    let config = match config_of(env, &ws, repo) {
        Ok(config) => config,
        Err(None) => return Exit::Fallback,
        Err(Some(Fail(msg))) => {
            writeln!(io.err, "overbridge: {msg}").unwrap_or_default();

            return Exit::Code(1);
        }
    };
    let program = std::env::var(PROGRAM_VAR).unwrap_or_else(|_| DEFAULT_PROGRAM.to_owned());
    let target = Target {
        env,
        ws: &ws,
        repo,
        config,
        program: &program,
        drive: browser_mcp_on(env),
    };

    if first.action == Action::Mcp {
        return hold_cmd::mcp(machine, &target, io);
    }

    exec(machine, &target, &first.action, first.headless, io)
}
