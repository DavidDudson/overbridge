//! `overbridge diff focus <file> [--open] [--ws name]`: tell a running diff viewer which file just changed, as `writeFocus` of `src/diff-focus.ts` does.
//!
//! The file is `<meta>/diff-focus/<ws>.json`, `{"seq":n,"recent":[newest first]}`, written under a `.lock` folder that is waited for
//! as TypeScript waits (2 s, a lock older than 5 s is taken over). `--open` then shows the viewer overlay.

use std::path::Path;
use std::time::{Duration, Instant};

use ob_cli::Env;
use serde_json::Value;

use crate::diff_overlay::Overlay;
use crate::diff_ws::{Failure, workspace};
use crate::node_args::parse;
use crate::{Exit, Io};

/// How long a held lock is waited for, and how old it must be to be taken over.
pub(crate) const LOCK_WAIT: Duration = Duration::from_millis(2_000);
pub(crate) const LOCK_STALE: Duration = Duration::from_millis(5_000);
/// How long to sleep between tries.
const LOCK_RETRY: Duration = Duration::from_millis(10);

/// The most paths `recent` keeps (`RECENT_MAX`).
const RECENT_MAX: usize = 30;

/// The absolute path TypeScript's `resolve` gives `path`: joined to the folder, `.`, `..` and empty parts folded away.
pub(crate) fn absolute(env: &Env, path: &str) -> Option<String> {
    let joined = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("{}/{path}", env.cwd.to_str()?)
    };
    let mut parts: Vec<&str> = Vec::new();

    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            other => parts.push(other),
        }
    }

    Some(format!("/{}", parts.join("/")))
}

/// What the file holds now: the sequence and the paths. None for a missing or unreadable file, as `parseFocus` reads it.
fn read(file: &Path) -> Option<(f64, Vec<String>)> {
    let Value::Object(raw) = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?
    else {
        return None;
    };
    let recent = raw
        .get("recent")
        .and_then(Value::as_array)
        .map_or_default(|list| {
            list.iter()
                .filter_map(|part| part.as_str().map(str::to_owned))
                .collect()
        });
    let seq = raw.get("seq").and_then(Value::as_f64).unwrap_or(0.0);

    Some((seq, recent))
}

/// What a running viewer is told: the sequence and the paths, newest first; None when there is no file.
pub(crate) fn read_focus(meta: &Path, ws: &str) -> Option<(f64, Vec<String>)> {
    read(&meta.join("diff-focus").join(format!("{ws}.json")))
}

/// Waits out `time` on a channel nothing sends to.
fn pause(time: Duration) {
    let (_keep, never) = std::sync::mpsc::channel::<()>();

    never.recv_timeout(time).unwrap_or_default();
}

/// Take the lock folder, waiting up to `wait`; a lock older than `stale` is removed first.
pub(crate) fn acquire(lock: &Path, wait: Duration, stale: Duration) -> bool {
    let deadline = Instant::now().checked_add(wait);

    loop {
        if std::fs::DirBuilder::new().create(lock).is_ok() {
            return true;
        }
        let old = std::fs::metadata(lock)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age > stale);

        if old {
            drop(std::fs::remove_dir_all(lock));

            continue;
        }
        if deadline.is_none_or(|end| Instant::now() >= end) {
            return false;
        }
        pause(LOCK_RETRY);
    }
}

fn refuse(io: &mut Io<'_>, message: &str) -> Exit {
    drop(writeln!(io.err, "overbridge: {message}"));

    Exit::Code(1)
}

/// Record `path` as the newest focus of `ws`; the error is what TypeScript says after `overbridge: `.
fn store_focus(meta: &Path, ws: &str, path: String, wait: Duration) -> Result<(), Failure> {
    let dir = meta.join("diff-focus");
    let file = dir.join(format!("{ws}.json"));
    let lock = dir.join(format!("{ws}.json.lock"));

    std::fs::create_dir_all(&dir).map_err(|failure| format!("{}: {failure}", dir.display()))?;

    if !acquire(&lock, wait, LOCK_STALE) {
        return Err(format!("diff-focus: {} is held; try again", lock.display()).into());
    }
    let (seq, mut recent) = read(&file)
        .filter(|(seq, _)| seq.fract() == 0.0 && (0.0..9e15).contains(seq))
        .unwrap_or((0.0, Vec::new()));

    recent.retain(|part| *part != path);
    recent.insert(0, path);
    recent.truncate(RECENT_MAX);
    // a float prints as 1, not 1.0, which is how JSON.stringify writes the sequence
    let text = format!(
        r#"{{"seq":{},"recent":{}}}"#,
        seq + 1.0,
        Value::from(recent)
    );
    let written = ob_fs::write_atomic(&file, text.as_bytes())
        .map_err(|failure| Failure(format!("{}: {failure}", file.display())));

    drop(std::fs::remove_dir(&lock));

    written
}

/// Tell the viewer of `ws` that `path` (absolute) changed; the turns panel's way in. Err when the lock is held or the file cannot be written.
pub(crate) fn write_focus(meta: &Path, ws: &str, path: &str) -> Result<(), Failure> {
    store_focus(meta, ws, path.to_owned(), LOCK_WAIT)
}

/// Run `diff focus` with `args` (the words after it).
pub(crate) fn run(env: &Env, overlay: &dyn Overlay, args: &[&str], io: &mut Io<'_>) -> Exit {
    run_waiting(env, overlay, args, io, LOCK_WAIT)
}

fn run_waiting(
    env: &Env,
    overlay: &dyn Overlay,
    args: &[&str],
    io: &mut Io<'_>,
    wait: Duration,
) -> Exit {
    let found = match parse(args, &["open"], &["ws"]) {
        Ok(found) => found,
        Err(failure) => return refuse(io, &failure.0),
    };
    let Some(path) = found.positionals.first() else {
        return refuse(
            io,
            "usage: overbridge diff focus <file> [--open] [--ws name]",
        );
    };
    let ws = match workspace(env, found.value("ws")) {
        Ok(ws) => ws,
        Err(message) => return refuse(io, &message.0),
    };
    let Some(abs) = absolute(env, path) else {
        return refuse(io, "the working folder is not text");
    };

    if let Err(message) = store_focus(&env.meta(), &ws, abs, wait) {
        return refuse(io, &message.0);
    }
    if found.has("open")
        && let Err(message) = overlay.show(env, &ws)
    {
        return refuse(io, &message.0);
    }

    Exit::Code(0)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    struct Shown(RefCell<Vec<String>>, Result<(), Failure>);

    impl Overlay for Shown {
        fn show(&self, _env: &Env, ws: &str) -> Result<(), Failure> {
            self.0.borrow_mut().push(ws.to_owned());

            self.1.clone()
        }

        fn open(&self, env: &Env, ws: &str) -> Result<(), Failure> {
            self.show(env, ws)
        }
    }

    fn world() -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().expect("tempdir");
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().join("w/app"),
            name: Some("w".to_owned()),
        };

        std::fs::create_dir_all(env.meta()).expect("meta");
        std::fs::write(
            env.meta().join("state.json"),
            r#"{"version":1,"workspaces":{"w":{"repos":{}},"x":{"repos":{}}}}"#,
        )
        .expect("state");

        (dir, env)
    }

    fn go(env: &Env, shown: &Shown, args: &[&str]) -> (Exit, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run_waiting(
            env,
            shown,
            args,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
            Duration::ZERO,
        );

        (exit, String::from_utf8_lossy(&err).into_owned())
    }

    fn nothing() -> Shown {
        Shown(RefCell::default(), Ok(()))
    }

    fn state(env: &Env, ws: &str) -> String {
        std::fs::read_to_string(env.meta().join(format!("diff-focus/{ws}.json")))
            .unwrap_or_default()
    }

    #[test]
    fn each_focus_leads_the_list_and_bumps_the_sequence() {
        let (_d, env) = world();

        for path in ["/a/one.rs", "/a/two.rs", "/a/one.rs"] {
            assert_eq!(go(&env, &nothing(), &[path]).0, Exit::Code(0));
        }

        assert_eq!(
            state(&env, "w"),
            r#"{"seq":3,"recent":["/a/one.rs","/a/two.rs"]}"#
        );
        assert!(!env.meta().join("diff-focus/w.json.lock").exists());
    }

    #[test]
    fn a_relative_path_is_taken_from_the_working_folder_and_the_list_is_capped() {
        let (_d, env) = world();

        assert_eq!(go(&env, &nothing(), &["src/../x.rs"]).0, Exit::Code(0));
        assert_eq!(
            state(&env, "w"),
            format!(
                r#"{{"seq":1,"recent":["{}/w/app/x.rs"]}}"#,
                env.root.display()
            )
        );

        for count in 0..40 {
            assert_eq!(
                go(&env, &nothing(), &[&format!("/f/{count}")]).0,
                Exit::Code(0)
            );
        }
        let kept: Value = serde_json::from_str(&state(&env, "w")).unwrap_or_default();

        assert_eq!(
            (
                kept["seq"].as_u64(),
                kept["recent"].as_array().map(Vec::len),
                kept["recent"][0].as_str()
            ),
            (Some(41), Some(30), Some("/f/39"))
        );
    }

    #[test]
    fn a_damaged_file_starts_again() {
        let (_d, env) = world();

        std::fs::create_dir_all(env.meta().join("diff-focus")).expect("dir");
        std::fs::write(env.meta().join("diff-focus/w.json"), "[").expect("file");

        assert_eq!(go(&env, &nothing(), &["/a"]).0, Exit::Code(0));
        assert_eq!(state(&env, "w"), r#"{"seq":1,"recent":["/a"]}"#);
    }

    #[test]
    fn the_flag_names_the_workspace_and_open_shows_the_viewer_after_the_write() {
        let (_d, env) = world();
        let shown = nothing();

        assert_eq!(
            go(&env, &shown, &["--ws", "x", "/a", "--open"]),
            (Exit::Code(0), String::new())
        );
        assert_eq!(
            (state(&env, "x"), state(&env, "w"), shown.0.take()),
            (
                r#"{"seq":1,"recent":["/a"]}"#.to_owned(),
                String::new(),
                vec!["x".to_owned()]
            )
        );
    }

    #[test]
    fn a_viewer_that_cannot_open_fails_after_the_focus_is_written() {
        let (_d, env) = world();
        let shown = Shown(
            RefCell::default(),
            Err("could not open the diff viewer".into()),
        );

        assert_eq!(
            go(&env, &shown, &["/a", "--open"]),
            (
                Exit::Code(1),
                "overbridge: could not open the diff viewer\n".to_owned()
            )
        );
        assert_eq!(state(&env, "w"), r#"{"seq":1,"recent":["/a"]}"#);
    }

    #[rstest]
    #[case::no_path(&[], "overbridge: usage: overbridge diff focus <file> [--open] [--ws name]\n")]
    #[case::unknown_ws(&["--ws", "nope", "/a"], "overbridge: no workspace 'nope'\n")]
    #[case::no_value(&["/a", "--ws"], "overbridge: Option '--ws <value>' argument missing\n")]
    fn a_bad_command_line_is_refused_and_writes_nothing(#[case] args: &[&str], #[case] want: &str) {
        let (_d, env) = world();

        assert_eq!(go(&env, &nothing(), args), (Exit::Code(1), want.to_owned()));
        assert!(!env.meta().join("diff-focus").exists());
    }

    #[test]
    fn a_session_outside_every_workspace_says_so() {
        let (_d, env) = world();
        let env = Env { name: None, ..env };

        assert_eq!(
            go(&env, &nothing(), &["/a"]),
            (
                Exit::Code(1),
                "overbridge: not inside a workspace; cd into one or pass --ws <name>\n".to_owned()
            )
        );
    }

    #[test]
    fn a_held_lock_is_refused_once_the_wait_is_over() {
        let (_d, env) = world();

        std::fs::create_dir_all(env.meta().join("diff-focus/w.json.lock")).expect("lock");

        let (exit, err) = go(&env, &nothing(), &["/a"]);

        assert_eq!(exit, Exit::Code(1));
        assert!(
            err.contains("diff-focus: ") && err.ends_with("w.json.lock is held; try again\n"),
            "{err}"
        );
        assert_eq!(state(&env, "w"), "");
    }

    #[rstest]
    #[case("/a/b", "/a/b")]
    #[case("x/../y", "/r/w/app/y")]
    #[case("./a//b/", "/r/w/app/a/b")]
    #[case("/", "/")]
    #[case("/../a", "/a")]
    fn a_path_resolves_as_node_resolves_it(#[case] path: &str, #[case] want: &str) {
        let env = Env {
            root: "/r".into(),
            cwd: "/r/w/app".into(),
            name: None,
        };

        assert_eq!(absolute(&env, path).as_deref(), Some(want));
    }

    #[test]
    fn a_stale_lock_is_taken_over() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lock = dir.path().join("l");

        std::fs::create_dir_all(&lock).expect("lock");

        assert!(!acquire(&lock, Duration::ZERO, Duration::from_secs(60)));

        std::fs::File::open(&lock)
            .and_then(|folder| folder.set_modified(std::time::SystemTime::UNIX_EPOCH))
            .expect("age the lock");

        assert!(acquire(&lock, Duration::ZERO, Duration::from_secs(60)));
    }
}
