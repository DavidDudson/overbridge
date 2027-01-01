//! `overbridge inbox` against `tests/golden/inbox.json`: output and inbox file after each step.

use ob_provider_github_actions_run::CI;
use std::error::Error;
use std::path::Path;

use ob_cli::Env;
use ob_work::{Exit, Io, run};
use pretty_assertions::assert_eq;
use serde_json::Value;

/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

type Res<T> = Result<T, Box<dyn Error>>;

fn text(step: &Value, key: &str) -> Option<String> {
    step.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn file_of(root: &Path, ws: &str) -> Option<String> {
    std::fs::read_to_string(root.join(".overbridge/inbox").join(format!("{ws}.json"))).ok()
}

#[test]
fn inbox_prints_and_writes_what_typescript_did() -> Res<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let steps: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/inbox.json"),
    )?)?;

    std::fs::create_dir_all(root.join(".overbridge"))?;
    std::fs::write(
        root.join(".overbridge/state.json"),
        r#"{"version":1,"workspaces":{"w1":{},"other":{}}}"#,
    )?;
    let env = Env {
        root: root.clone(),
        cwd: root.clone(),
        name: Some("w1".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    for step in &steps {
        let mut args = vec!["inbox".to_owned()];

        args.extend(
            step["args"]
                .as_array()
                .ok_or("args")?
                .iter()
                .filter_map(|word| word.as_str().map(str::to_owned)),
        );
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            (&env, BOTS),
            &args,
            (
                ob_provider::registry![],
                CI.runs,
                ob_provider_github_run::FORGE,
                &[],
            ),
            &mut Io {
                now_ms: step["now"].as_u64().ok_or("now")?,
                out: &mut out,
                err: &mut err,
            },
        );
        let want_lines: Vec<String> = step["lines"]
            .as_array()
            .ok_or("lines")?
            .iter()
            .filter_map(|line| line.as_str().map(str::to_owned))
            .collect();
        let want_error = text(step, "error");
        let got_lines: Vec<String> = String::from_utf8(out)?.lines().map(str::to_owned).collect();

        assert_eq!(got_lines.join("\n"), want_lines.join("\n"), "{args:?}");
        assert_eq!(
            (exit, String::from_utf8(err)?.trim_end().to_owned()),
            (
                Exit::Code(i32::from(want_error.is_some())),
                want_error.unwrap_or_default()
            ),
            "{args:?}"
        );
        assert_eq!(file_of(&root, "w1"), text(step, "w1"), "{args:?}");
        assert_eq!(file_of(&root, "other"), text(step, "other"), "{args:?}");
    }

    Ok(())
}

#[test]
fn a_workspace_that_is_not_in_the_state_is_refused() -> Res<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;

    std::fs::create_dir_all(root.join(".overbridge"))?;
    std::fs::write(
        root.join(".overbridge/state.json"),
        r#"{"version":1,"workspaces":{}}"#,
    )?;
    let env = Env {
        root: root.clone(),
        cwd: root,
        name: Some("gone".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run(
        (&env, BOTS),
        &["inbox".to_owned(), "read".to_owned()],
        (
            ob_provider::registry![],
            CI.runs,
            ob_provider_github_run::FORGE,
            &[],
        ),
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );

    assert_eq!(
        (
            exit,
            String::from_utf8(err)?.trim_end().to_owned(),
            out.is_empty()
        ),
        (
            Exit::Code(1),
            "overbridge: no workspace 'gone'".to_owned(),
            true
        )
    );

    Ok(())
}
