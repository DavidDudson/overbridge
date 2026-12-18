//! `overbridge diff --toggle scope|mode|context`: flip one switch of the view a following `diff` opens on, as `toggled` and
//! `writeDiffView` of `src/diff-view.ts` do. The file is `<meta>/diff-view/<ws>.json`: `scope`, `mode`, `relaxed` and the pinned turn `at`.
//!
//! Any other flag, `--ws`, an unknown switch and a turn time that is not a whole number stay with TypeScript.

use ob_cli::Env;
use serde_json::Value;

use crate::Exit;

/// The switches of a view; the default is the branch, focused, not relaxed.
#[derive(Debug, Clone, Copy, Default)]
struct View {
    turn: bool,
    full: bool,
    relaxed: bool,
    at: Option<i64>,
}

/// The view a file holds; a field it does not hold validly keeps its default. Err for an `at` TypeScript would keep as a fraction.
fn parse(raw: &str) -> Result<View, ()> {
    let Ok(Value::Object(view)) = serde_json::from_str::<Value>(raw) else {
        return Ok(View::default());
    };
    let at = match view.get("at") {
        Some(Value::Number(number)) => Some(number.as_i64().ok_or(())?),
        _ => None,
    };
    let text = |key: &str| view.get(key).and_then(Value::as_str);

    Ok(View {
        turn: text("scope") == Some("turn"),
        full: text("mode") == Some("full"),
        relaxed: view.get("relaxed") == Some(&Value::Bool(true)),
        at,
    })
}

/// `JSON.stringify` of the view: `scope`, `mode`, `relaxed`, then `at` when pinned.
fn render(view: &View) -> String {
    let View {
        turn,
        full,
        relaxed,
        at,
    } = *view;

    format!(
        r#"{{"scope":"{}","mode":"{}","relaxed":{relaxed}{}}}"#,
        if turn { "turn" } else { "branch" },
        if full { "full" } else { "focused" },
        at.map_or_default(|at| format!(r#","at":{at}"#))
    )
}

/// Run `diff --toggle` with `args` (the words after it): one switch.
pub(crate) fn run(env: &Env, args: &[&str]) -> Exit {
    let ([switch], Some(ws)) = (args, env.name.as_deref()) else {
        return Exit::Fallback;
    };

    if ws.is_empty() || ws.contains('/') || !matches!(*switch, "scope" | "mode" | "context") {
        return Exit::Fallback;
    }
    let dir = env.meta().join("diff-view");
    let file = dir.join(format!("{ws}.json"));
    let held =
        std::fs::read_to_string(&file).map_or_else(|_| Ok(View::default()), |raw| parse(&raw));
    let Ok(View {
        turn,
        full,
        relaxed,
        at,
    }) = held
    else {
        return Exit::Fallback;
    };
    let (turn, full, relaxed) = match *switch {
        "scope" => (!turn, full, relaxed),
        "mode" => (turn, !full, relaxed),
        _ => (turn, full, !relaxed),
    };

    if std::fs::create_dir_all(&dir).is_err()
        || ob_fs::write_atomic(
            &file,
            render(&View {
                turn,
                full,
                relaxed,
                at,
            })
            .as_bytes(),
        )
        .is_err()
    {
        return Exit::Fallback;
    }

    Exit::Code(0)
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

    fn view(env: &Env) -> String {
        std::fs::read_to_string(env.meta().join("diff-view/w.json")).unwrap_or_default()
    }

    #[rstest]
    #[case("scope", r#"{"scope":"turn","mode":"focused","relaxed":false}"#)]
    #[case("mode", r#"{"scope":"branch","mode":"full","relaxed":false}"#)]
    #[case("context", r#"{"scope":"branch","mode":"focused","relaxed":true}"#)]
    fn a_switch_flips_one_field_of_the_default_view(#[case] switch: &str, #[case] want: &str) {
        let (_d, env) = world();

        assert_eq!(run(&env, &[switch]), Exit::Code(0));
        assert_eq!(view(&env), want);
    }

    #[test]
    fn a_second_flip_goes_back_and_a_pinned_turn_is_kept() {
        let (_d, env) = world();

        std::fs::create_dir_all(env.meta().join("diff-view")).expect("dir");
        std::fs::write(
            env.meta().join("diff-view/w.json"),
            r#"{"mode":"full","scope":"turn","relaxed":true,"at":1700,"extra":1}"#,
        )
        .expect("file");

        assert_eq!(run(&env, &["scope"]), Exit::Code(0));
        assert_eq!(
            view(&env),
            r#"{"scope":"branch","mode":"full","relaxed":true,"at":1700}"#
        );
    }

    #[rstest]
    #[case(&["other"])]
    #[case(&["scope", "--ws", "x"])]
    #[case(&["--stats"])]
    #[case(&[])]
    fn anything_else_is_typescripts_and_writes_nothing(#[case] args: &[&str]) {
        let (_d, env) = world();

        assert_eq!(run(&env, args), Exit::Fallback);
        assert_eq!(view(&env), "");
    }

    #[test]
    fn a_fractional_turn_time_is_typescripts() {
        let (_d, env) = world();

        std::fs::create_dir_all(env.meta().join("diff-view")).expect("dir");
        std::fs::write(env.meta().join("diff-view/w.json"), r#"{"at":1.5}"#).expect("file");

        assert_eq!(run(&env, &["mode"]), Exit::Fallback);
        assert_eq!(view(&env), r#"{"at":1.5}"#);
    }
}
