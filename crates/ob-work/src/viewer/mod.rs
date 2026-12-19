//! The diff viewer: the tab's diff column (`diff pane`) and the diff overlay (`diff viewer`), as `src/diff-viewer*.ts` drew them.
//! The pure modules are tested against output recorded from the TypeScript; `session` is the loop over a `Term`, `tty` the real one.
//!
//! The command is total: a config that does not load gives the default settings, and a pinned turn that is not a whole number is
//! read as no pin.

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
use crate::diff_ws::{Failure, workspace};
use crate::node_args::parse;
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

/// Read the words and the workspace, then show the viewer.
fn start(env: &Env, git: &dyn DiffGit, mode: Mode, args: &[&str]) -> Result<(), Failure> {
    let flags: &[&str] = if mode == Mode::Viewer { &["pane"] } else { &[] };
    let found = parse(args, flags, &["ws"]).map_err(|failure| failure.0)?;
    let ws = workspace(env, found.value("ws"))?;
    // a config that does not load gives the default settings, so a bad config never hides a diff
    let layers = ob_config::load_root_layers(&env.root.join("config.yml")).ok();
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
        ws: &ws,
        layers: layers.as_ref(),
        clock: &clock,
    };
    let column = if mode == Mode::Pane || found.has("pane") {
        Column::Tab
    } else {
        Column::Overlay
    };

    if mode == Mode::Viewer {
        show(&deps, column);

        return Ok(());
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

/// Run `diff pane` or `diff viewer` with `args` (the words after it).
pub(crate) fn run(
    env: &Env,
    git: &dyn DiffGit,
    mode: Mode,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    match start(env, git, mode, args) {
        Ok(()) => Exit::Code(0),
        Err(message) => {
            drop(writeln!(io.err, "overbridge: {message}"));

            Exit::Code(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    /// Git is never asked: every case here is refused before the viewer draws.
    struct NoGit;

    impl DiffGit for NoGit {
        fn trimmed(&self, _dir: &Path, _args: &[&str]) -> Option<String> {
            None
        }

        fn raw(
            &self,
            _dir: &Path,
            _args: &[String],
            _env: &[(&str, &str)],
            _limit: Duration,
        ) -> Option<String> {
            None
        }

        fn tree(&self, _dir: &Path) -> Option<String> {
            None
        }

        fn difft(&self) -> bool {
            false
        }
    }

    #[rstest]
    #[case(Mode::Pane, &["--pane"], "Unknown option '--pane'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--pane\"")]
    #[case(Mode::Viewer, &["--bogus"], "Unknown option '--bogus'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--bogus\"")]
    #[case(Mode::Viewer, &["--ws"], "Option '--ws <value>' argument missing")]
    #[case(Mode::Pane, &["--ws", "nope"], "no workspace 'nope'")]
    fn a_bad_command_line_is_refused_in_typescripts_words(
        #[case] mode: Mode,
        #[case] args: &[&str],
        #[case] want: &str,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");

        std::fs::create_dir_all(dir.path().join(".overbridge")).expect("meta");
        std::fs::write(
            dir.path().join(".overbridge/state.json"),
            r#"{"version":1,"workspaces":{"w":{"repos":{}}}}"#,
        )
        .expect("state");
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().join("w"),
            name: Some("w".to_owned()),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        };

        assert_eq!(run(&env, &NoGit, mode, args, &mut io), Exit::Code(1));
        assert_eq!(
            String::from_utf8(err).expect("utf8"),
            format!("overbridge: {want}\n")
        );
    }
}
