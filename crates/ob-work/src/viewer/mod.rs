//! The diff viewer: the tab's diff column (`diff pane`) and the diff overlay (`diff viewer`), as `src/diff-viewer*.ts` drew them.
//! The pure modules are tested against output recorded from the TypeScript; `session` is the loop over a `Term`, `tty` the real one.
//!
//! `--ws`, an owner layer in the root config, a repo whose config only TypeScript reads and a workspace this cannot list stay with
//! TypeScript.

mod data;
mod input;
mod marks;
mod panel_data;
mod rows;
mod select;
mod session;
mod step;
pub(crate) mod term;
mod tty;
mod view;
mod words;

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod session_tests;

use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ob_cli::Env;

use crate::diff_git::DiffGit;
use crate::diff_show::{repos_of, root_layers, settings_in};
use crate::{Exit, Io};

use self::data::Deps;
use self::session::Session;
use self::step::Column;

/// A viewer that exits sooner than this was not shown (no terminal): wait before looking again instead of spinning.
const PAGER_MIN: Duration = Duration::from_millis(200);

/// How long a following diff waits before it looks for changes again.
const FOLLOW_POLL: Duration = Duration::from_secs(5);

/// The two ways in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The tab's own diff column: never closes, and starts again when it could not be shown.
    Pane,
    /// The overlay (`--pane`: the inline layout, once).
    Viewer,
}

/// The time of day of a time in milliseconds, in the local zone, as `toTimeString().slice(0, 5)` gives it.
fn local_clock(ms: i64) -> String {
    let secs = (ms / 1000).to_string();
    let run = |args: [&str; 3]| {
        let out = Command::new("date")
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;

        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
            .filter(|text| text.len() == 5)
    };

    run(["-d", &format!("@{secs}"), "+%H:%M"])
        .or_else(|| run(["-r", &secs, "+%H:%M"]))
        .unwrap_or_else(|| "--:--".to_owned())
}

/// What `--ws` and `--pane` say; None for anything else.
fn parse_args<'a>(mode: Mode, args: &[&'a str]) -> Option<(Option<&'a str>, bool)> {
    let mut ws = None;
    let mut pane = false;
    let mut rest = args.iter();

    while let Some(arg) = rest.next() {
        match *arg {
            "--ws" if ws.is_none() => ws = Some(*rest.next()?),
            "--pane" if mode == Mode::Viewer => pane = true,
            _ => return None,
        }
    }

    Some((ws, pane))
}

/// Waits out `time` on a channel nothing sends to.
fn wait(time: Duration) {
    let (_keep, never) = std::sync::mpsc::channel::<()>();

    never.recv_timeout(time).unwrap_or_default();
}

/// Show the viewer once; returns at once when there is no terminal.
fn show(deps: &Deps<'_>, column: Column) {
    if let Some(tty) = tty::Tty::open() {
        Session::new(deps, tty, column).run();
    }
}

/// Run `diff pane` or `diff viewer` with `args` (the words after it).
pub(crate) fn run(
    env: &Env,
    git: &dyn DiffGit,
    mode: Mode,
    args: &[&str],
    _io: &mut Io<'_>,
) -> Exit {
    let Some((flag, pane)) = parse_args(mode, args) else {
        return Exit::Fallback;
    };
    // `--ws` names another workspace than the one the session is in: TypeScript resolves it
    let Some(ws) = flag
        .or(env.name.as_deref())
        .filter(|ws| !ws.is_empty() && !ws.contains('/'))
    else {
        return Exit::Fallback;
    };
    let (Some(repos), Ok(layers)) = (repos_of(env, ws), root_layers(env)) else {
        return Exit::Fallback;
    };

    if repos
        .iter()
        .any(|repo| settings_in(layers.as_ref(), &env.root.join(ws).join(repo), repo).is_none())
    {
        return Exit::Fallback;
    }
    if !view::representable(&env.meta(), ws) {
        return Exit::Fallback;
    }
    let cache = std::cell::RefCell::new(HashMap::new());
    let clock = |ms: i64| {
        cache
            .borrow_mut()
            .entry(ms)
            .or_insert_with(|| local_clock(ms))
            .clone()
    };
    let deps = Deps {
        env,
        git,
        ws,
        layers: layers.as_ref(),
        clock: &clock,
    };
    let column = if mode == Mode::Pane || pane {
        Column::Tab
    } else {
        Column::Overlay
    };

    if mode == Mode::Viewer {
        show(&deps, column);

        return Exit::Code(0);
    }

    loop {
        let started = Instant::now();

        show(&deps, column);

        // a viewer that could not run (no tty) returns at once: wait instead of spinning
        if started.elapsed() < PAGER_MIN {
            wait(FOLLOW_POLL);
        }
    }
}
