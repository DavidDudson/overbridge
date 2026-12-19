//! `overbridge diff --toggle scope|mode|context`: flip one switch of the view a following `diff` opens on, as `toggled` and
//! `writeDiffView` of `src/diff-view.ts` do. The file is `<meta>/diff-view/<ws>.json`: `scope`, `mode`, `relaxed` and the pinned turn `at`.
//!
//! `--ws name` picks the workspace; a bad switch and an unknown option are worded as TypeScript words them.

use std::path::Path;

use ob_cli::Env;
use serde_json::{Number, Value};

use crate::diff_ws::workspace;
use crate::node_args::parse;
use crate::{Exit, Io};

/// The switches of a view; the default is the branch, focused, not relaxed.
#[derive(Debug, Clone, Default)]
struct View {
    turn: bool,
    full: bool,
    relaxed: bool,
    at: Option<Number>,
}

/// The view a file holds; a field it does not hold validly keeps its default.
fn parse_view(raw: &str) -> View {
    let Ok(Value::Object(view)) = serde_json::from_str::<Value>(raw) else {
        return View::default();
    };
    let at = match view.get("at") {
        Some(Value::Number(number)) => Some(number.clone()),
        _ => None,
    };
    let text = |key: &str| view.get(key).and_then(Value::as_str);

    View {
        turn: text("scope") == Some("turn"),
        full: text("mode") == Some("full"),
        relaxed: view.get("relaxed") == Some(&Value::Bool(true)),
        at,
    }
}

/// `JSON.stringify` of the view: `scope`, `mode`, `relaxed`, then `at` when pinned.
fn render(view: &View) -> String {
    format!(
        r#"{{"scope":"{}","mode":"{}","relaxed":{}{}}}"#,
        if view.turn { "turn" } else { "branch" },
        if view.full { "full" } else { "focused" },
        view.relaxed,
        view.at
            .as_ref()
            .map_or_default(|at| format!(r#","at":{at}"#))
    )
}

/// Flip `switch` in the view `ws` holds, writing it back; the error is what TypeScript says after `overbridge: `.
pub(crate) fn toggle(meta: &Path, ws: &str, switch: &str) -> Result<(), String> {
    let dir = meta.join("diff-view");
    let file = dir.join(format!("{ws}.json"));
    let held =
        std::fs::read_to_string(&file).map_or_else(|_| View::default(), |raw| parse_view(&raw));
    let View {
        turn,
        full,
        relaxed,
        at,
    } = held;
    let (turn, full, relaxed) = match switch {
        "scope" => (!turn, full, relaxed),
        "mode" => (turn, !full, relaxed),
        _ => (turn, full, !relaxed),
    };

    std::fs::create_dir_all(&dir).map_err(|failure| format!("{}: {failure}", dir.display()))?;

    ob_fs::write_atomic(
        &file,
        render(&View {
            turn,
            full,
            relaxed,
            at,
        })
        .as_bytes(),
    )
    .map_err(|failure| format!("{}: {failure}", file.display()))
}

/// Point `ws`'s view at a turn (`None`: the newest, which follows the live one), keeping its mode.
pub(crate) fn show_turn(meta: &Path, ws: &str, at: Option<i64>) -> Result<(), String> {
    let dir = meta.join("diff-view");
    let file = dir.join(format!("{ws}.json"));
    let held =
        std::fs::read_to_string(&file).map_or_else(|_| View::default(), |raw| parse_view(&raw));
    let at = at.map(Number::from);

    if held.turn && held.at == at {
        return Ok(());
    }

    std::fs::create_dir_all(&dir).map_err(|failure| format!("{}: {failure}", dir.display()))?;

    ob_fs::write_atomic(
        &file,
        render(&View {
            turn: true,
            at,
            ..held
        })
        .as_bytes(),
    )
    .map_err(|failure| format!("{}: {failure}", file.display()))
}

/// Run `diff --toggle` with `args` (the words after it): one switch, and `--ws`.
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let refuse = |io: &mut Io<'_>, message: &str| {
        drop(writeln!(io.err, "overbridge: {message}"));

        Exit::Code(1)
    };
    let found = match parse(args, &[], &["ws"]) {
        Ok(found) => found,
        Err(failure) => return refuse(io, &failure.0),
    };
    let ws = match workspace(env, found.value("ws")) {
        Ok(ws) => ws,
        Err(message) => return refuse(io, &message),
    };

    match found.positionals.first().map(String::as_str) {
        Some(switch @ ("scope" | "mode" | "context")) => {
            toggle(&env.meta(), &ws, switch).map_or_else(|message| refuse(io, &message), |()| Exit::Code(0))
        }
        Some(_) => refuse(io, "--toggle: use scope, mode or context"),
        None => refuse(io, "Option '--toggle <value>' argument missing"),
    }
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

        std::fs::create_dir_all(env.meta()).expect("meta");
        std::fs::write(
            env.meta().join("state.json"),
            r#"{"version":1,"workspaces":{"w":{"repos":{}},"x":{"repos":{}}}}"#,
        )
        .expect("state");

        (dir, env)
    }

    fn view(env: &Env, ws: &str) -> String {
        std::fs::read_to_string(env.meta().join(format!("diff-view/{ws}.json"))).unwrap_or_default()
    }

    fn go(env: &Env, args: &[&str]) -> (Exit, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            env,
            args,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        (exit, String::from_utf8_lossy(&err).into_owned())
    }

    #[rstest]
    #[case("scope", r#"{"scope":"turn","mode":"focused","relaxed":false}"#)]
    #[case("mode", r#"{"scope":"branch","mode":"full","relaxed":false}"#)]
    #[case("context", r#"{"scope":"branch","mode":"focused","relaxed":true}"#)]
    fn a_switch_flips_one_field_of_the_default_view(#[case] switch: &str, #[case] want: &str) {
        let (_d, env) = world();

        assert_eq!(go(&env, &[switch]), (Exit::Code(0), String::new()));
        assert_eq!(view(&env, "w"), want);
    }

    #[rstest]
    #[case(
        r#"{"mode":"full","scope":"turn","relaxed":true,"at":1700,"extra":1}"#,
        r#"{"scope":"branch","mode":"full","relaxed":true,"at":1700}"#
    )]
    #[case(
        r#"{"at":1.5}"#,
        r#"{"scope":"turn","mode":"focused","relaxed":false,"at":1.5}"#
    )]
    fn a_flip_keeps_the_pinned_turn_even_when_it_is_a_fraction(
        #[case] held: &str,
        #[case] want: &str,
    ) {
        let (_d, env) = world();

        std::fs::create_dir_all(env.meta().join("diff-view")).expect("dir");
        std::fs::write(env.meta().join("diff-view/w.json"), held).expect("file");

        assert_eq!(go(&env, &["scope"]).0, Exit::Code(0));
        assert_eq!(view(&env, "w"), want);
    }

    #[test]
    fn the_flag_names_another_workspace() {
        let (_d, env) = world();

        assert_eq!(go(&env, &["mode", "--ws", "x"]).0, Exit::Code(0));
        assert_eq!(
            (view(&env, "w"), view(&env, "x")),
            (
                String::new(),
                r#"{"scope":"branch","mode":"full","relaxed":false}"#.to_owned()
            )
        );
    }

    #[rstest]
    #[case(&["other"], "overbridge: --toggle: use scope, mode or context\n")]
    #[case(&[], "overbridge: Option '--toggle <value>' argument missing\n")]
    #[case(&["scope", "--ws", "nope"], "overbridge: no workspace 'nope'\n")]
    #[case(&["--stats"], "overbridge: Unknown option '--stats'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--stats\"\n")]
    fn a_bad_command_line_is_refused_and_writes_nothing(#[case] args: &[&str], #[case] want: &str) {
        let (_d, env) = world();

        assert_eq!(go(&env, args), (Exit::Code(1), want.to_owned()));
        assert_eq!(view(&env, "w"), "");
    }
}
