//! `orchestration_launch` over every case of `golden/claude.json`, which was recorded from the TypeScript `firstSessionArgs` and `orchestrationArgs` before they were deleted;
//! `firstSessionArgs`, `scaffoldOrchestration` and `orchestrationArgs`: the first session's args, the argv, the settings file the tab's
//! Claude loads, the Code Mode env and what the launch printed on stderr.

use std::path::Path;

use ob_cli::Env;
use ob_life::{Io, Vars, orchestration_launch};
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

type Res<Out> = Result<Out, Box<dyn std::error::Error>>;

const GOLDEN: &str = include_str!("golden/claude.json");

/// Every tmux call fails: a launch never touches the multiplexer.
struct NoTmux;

impl Exec for NoTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("")
    }
}

fn words(case: &Value, key: &str) -> Vec<String> {
    case.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// The environment the recorder launched under.
fn launch_vars(root: &Path, package: &Path) -> Vars {
    let at = |name: &str| root.join(name).display().to_string();

    Vars::from([
        ("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
        ("HOME".to_owned(), at("home")),
        ("XDG_CACHE_HOME".to_owned(), at("cache")),
        ("CLAUDE_CONFIG_DIR".to_owned(), at("claude-config")),
        ("OVERBRIDGE_ROOT".to_owned(), root.display().to_string()),
        ("OVERBRIDGE_HOOK_BIN".to_owned(), "/opt/ob-hook".to_owned()),
        ("OVERBRIDGE_OB".to_owned(), "/opt/ob".to_owned()),
        (
            "OVERBRIDGE_PACKAGE".to_owned(),
            package.display().to_string(),
        ),
        ("OVERBRIDGE_SELF".to_owned(), "/usr/bin/ob".to_owned()),
    ])
}

/// What one case gave, in the shape the recorder keeps it, with the root and the package folder replaced.
fn launched(case: &Value) -> Res<Value> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?.join("root");
    let package = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let vars = launch_vars(&root, &package);

    for folder in ["home", "claude-config", ".overbridge"] {
        std::fs::create_dir_all(root.join(folder))?;
    }
    std::fs::write(
        root.join(".overbridge/state.json"),
        serde_json::to_string_pretty(&json!({ "version": 1, "workspaces": {} }))?,
    )?;

    if let Some(config) = case.get("config").and_then(Value::as_str) {
        std::fs::write(root.join("config.yml"), config)?;
    }
    let env = Env {
        root: root.clone(),
        cwd: root.clone(),
        name: None,
    };
    let mux = Client::new(NoTmux, Options::default());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let lookup = vars.clone();
    let tab = case.get("tab").and_then(Value::as_str).ok_or("tab")?;
    let result = orchestration_launch(
        &env,
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
            mux: &mux,
            var: &|key| lookup.get(key).cloned(),
            host: None,
            obd: None,
            stdin: &String::new,
        },
        tab,
        &words(case, "extra"),
        &vars,
    );
    let mut got = serde_json::Map::new();

    match result {
        Ok(launch) => {
            let code_mode = launch
                .env
                .get("CLAUDE_CODE_EXPERIMENTAL_CODE_MODE")
                .ok_or("code mode")?;

            got.insert("first".to_owned(), json!(launch.first));
            got.insert("argv".to_owned(), json!(launch.argv));
            got.insert(
                "settings".to_owned(),
                json!(std::fs::read_to_string(&launch.settings)?),
            );
            got.insert(
                "env".to_owned(),
                json!({ "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE": code_mode }),
            );
        }
        Err(fault) => {
            got.insert("error".to_owned(), json!(fault.to_string()));
        }
    }
    got.insert("stderr".to_owned(), json!(String::from_utf8(err)?.trim()));
    got.insert(
        "planned".to_owned(),
        json!(root.join(".overbridge/orchestration/plans").exists()),
    );
    assert!(out.is_empty(), "a launch printed on stdout");
    let text = serde_json::to_string(&got)?
        .replace(&root.display().to_string(), "@ROOT@")
        .replace(&package.display().to_string(), "@PKG@");

    Ok(serde_json::from_str(&text)?)
}

#[test]
fn every_case_launches_as_the_typescript_did() -> Res<()> {
    let golden: Value = serde_json::from_str(GOLDEN)?;

    for (name, case) in golden.as_object().ok_or("golden")? {
        let got = launched(case)?;
        let want: serde_json::Map<String, Value> = [
            "first", "argv", "settings", "env", "error", "stderr", "planned",
        ]
        .iter()
        .filter_map(|key| {
            case.get(*key)
                .map(|value| ((*key).to_owned(), value.clone()))
        })
        .collect();

        assert_eq!(Value::Object(want), got, "case {name}");
    }

    Ok(())
}

#[test]
fn a_launch_prints_nothing_of_its_own() -> Res<()> {
    let golden: Value = serde_json::from_str(GOLDEN)?;

    for (name, case) in golden.as_object().ok_or("golden")? {
        assert_eq!(
            launched(case)?.get("stderr").and_then(Value::as_str),
            Some(""),
            "case {name}"
        );
    }

    Ok(())
}
