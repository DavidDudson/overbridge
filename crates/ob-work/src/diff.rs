//! `overbridge diff focus <file>`: tell a running diff viewer which file just changed, as `writeFocus` of `src/diff-focus.ts` does.
//!
//! The file is `<meta>/diff-focus/<ws>.json`, `{"seq":n,"recent":[newest first]}`. Everything else under `diff` (the panes, `--open`, the
//! flag-driven diff, `open`) stays with TypeScript, as does a held lock (TypeScript waits for it) and a path it would normalise.

use ob_cli::Env;
use serde_json::Value;

use crate::Exit;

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
fn read(file: &std::path::Path) -> Option<(f64, Vec<String>)> {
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
pub(crate) fn read_focus(meta: &std::path::Path, ws: &str) -> Option<(f64, Vec<String>)> {
    read(&meta.join("diff-focus").join(format!("{ws}.json")))
}

/// Run `diff focus` with `args` (the words after it).
pub(crate) fn run(env: &Env, args: &[&str]) -> Exit {
    let (&[path], Some(ws)) = (args, env.name.as_deref()) else {
        return Exit::Fallback;
    };
    let Some(path) = absolute(env, path).filter(|_| !ws.is_empty() && !ws.contains('/')) else {
        return Exit::Fallback;
    };

    match write_focus(&env.meta(), ws, &path) {
        Ok(()) => Exit::Code(0),
        Err(()) => Exit::Fallback,
    }
}

/// Tell the viewer of `ws` that `path` (absolute) changed. Err when the lock is held or the file cannot be written.
pub(crate) fn write_focus(meta: &std::path::Path, ws: &str, path: &str) -> Result<(), ()> {
    let dir = meta.join("diff-focus");
    let file = dir.join(format!("{ws}.json"));
    let lock = dir.join(format!("{ws}.json.lock"));

    if std::fs::create_dir_all(&dir).is_err() || std::fs::DirBuilder::new().create(&lock).is_err() {
        // held, or unwritable: TypeScript waits for the lock and words a failure
        return Err(());
    }
    let (seq, mut recent) = read(&file).unwrap_or((0.0, Vec::new()));
    let done = (seq.fract() == 0.0 && (0.0..9e15).contains(&seq)).then(|| {
        recent.retain(|part| part != path);
        recent.insert(0, path.to_owned());
        recent.truncate(RECENT_MAX);
        // a float prints as 1, not 1.0, which is how JSON.stringify writes the sequence
        let text = format!(
            r#"{{"seq":{},"recent":{}}}"#,
            seq + 1.0,
            Value::from(recent)
        );

        ob_fs::write_atomic(&file, text.as_bytes()).is_ok()
    });

    drop(std::fs::remove_dir(&lock));

    if done == Some(true) { Ok(()) } else { Err(()) }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn world() -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().expect("tempdir");
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().join("w/app"),
            name: Some("w".to_owned()),
        };

        (dir, env)
    }

    fn state(env: &Env) -> String {
        std::fs::read_to_string(env.meta().join("diff-focus/w.json")).unwrap_or_default()
    }

    #[test]
    fn each_focus_leads_the_list_and_bumps_the_sequence() {
        let (_d, env) = world();

        for path in ["/a/one.rs", "/a/two.rs", "/a/one.rs"] {
            assert_eq!(run(&env, &[path]), Exit::Code(0));
        }

        assert_eq!(
            state(&env),
            r#"{"seq":3,"recent":["/a/one.rs","/a/two.rs"]}"#
        );
        assert!(!env.meta().join("diff-focus/w.json.lock").exists());
    }

    #[test]
    fn a_relative_path_is_taken_from_the_working_folder_and_the_list_is_capped() {
        let (_d, env) = world();

        assert_eq!(run(&env, &["src/x.rs"]), Exit::Code(0));
        assert_eq!(
            state(&env),
            format!(
                r#"{{"seq":1,"recent":["{}/w/app/src/x.rs"]}}"#,
                env.root.display()
            )
        );

        for count in 0..40 {
            assert_eq!(run(&env, &[&format!("/f/{count}")]), Exit::Code(0));
        }
        let kept: Value = serde_json::from_str(&state(&env)).unwrap_or_default();

        assert_eq!(
            (
                kept["seq"].as_u64(),
                kept["recent"].as_array().map(Vec::len)
            ),
            (Some(41), Some(30))
        );
        assert_eq!(kept["recent"][0], "/f/39");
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
    fn a_damaged_file_starts_again() {
        let (_d, env) = world();

        std::fs::create_dir_all(env.meta().join("diff-focus")).expect("dir");
        std::fs::write(env.meta().join("diff-focus/w.json"), "[").expect("file");

        assert_eq!(run(&env, &["/a"]), Exit::Code(0));
        assert_eq!(state(&env), r#"{"seq":1,"recent":["/a"]}"#);
    }

    #[rstest]
    #[case::no_path(&[])]
    #[case::open_flag(&["/a", "--open"])]
    #[case::ws_flag(&["--ws", "x", "/a"])]
    fn what_typescript_words_is_left_to_it_and_writes_nothing(#[case] args: &[&str]) {
        let (_d, env) = world();

        assert_eq!(run(&env, args), Exit::Fallback);
        assert!(!env.meta().join("diff-focus").exists());
    }

    #[test]
    fn a_held_lock_or_no_workspace_is_left_to_typescript() {
        let (_d, env) = world();

        std::fs::create_dir_all(env.meta().join("diff-focus/w.json.lock")).expect("lock");
        assert_eq!(run(&env, &["/a"]), Exit::Fallback);
        assert_eq!(state(&env), "");
        assert_eq!(run(&Env { name: None, ..env }, &["/a"]), Exit::Fallback);
    }
}
