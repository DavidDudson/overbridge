//! `first_launch` over every world of `golden/agent-invocation.json`, which was recorded from the TypeScript `agentInvocation` before it was deleted, as the
//! TypeScript `firstLaunch`: the spawn spec, the files the launch kept, the git hooks it wrote and what it printed on stderr.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use ob_cli::Env;
use ob_life::{Io, Vars, first_launch};
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

type Res<Out> = Result<Out, Box<dyn std::error::Error>>;

const GOLDEN: &str = include_str!("golden/agent-invocation.json");

/// What a launch leaves that the golden keeps, relative to the root.
const KEPT: [&str; 4] = [
    ".overbridge/plugins.settings.json",
    ".overbridge/agent/w1.shell",
    "claude-config/.claude.json",
    "agy-settings.json",
];

/// Every tmux call fails: a launch never touches the multiplexer.
struct NoTmux;

impl Exec for NoTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("")
    }
}

fn write_file(path: &Path, text: &str) -> Res<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)?;

    Ok(())
}

fn entries<'json>(world: &'json Value, key: &str) -> Vec<(&'json String, &'json Value)> {
    world
        .get(key)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .collect()
}

fn paths<'json>(world: &'json Value, key: &str) -> Vec<&'json str> {
    world
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// The world of a case, as the recorder builds it.
fn build(root: &Path, world: &Value, config_dir: &Path) -> Res<()> {
    for folder in ["home", "claude-config", ".overbridge"] {
        std::fs::create_dir_all(root.join(folder))?;
    }
    let workspaces = world.get("workspaces").ok_or("no workspaces")?;
    let state = json!({ "version": 1, "workspaces": workspaces });

    write_file(
        &root.join(".overbridge/state.json"),
        &serde_json::to_string_pretty(&state)?,
    )?;

    if let Some(config) = world.get("config").and_then(Value::as_str) {
        write_file(&root.join("config.yml"), config)?;
    }

    for (ws, record) in entries(world, "workspaces") {
        std::fs::create_dir_all(root.join(ws))?;

        for repo in entries(record, "repos") {
            std::fs::create_dir_all(root.join(ws).join(repo.0))?;
        }
    }

    for (path, text) in entries(world, "files") {
        write_file(&root.join(path), text.as_str().ok_or("file text")?)?;
    }

    for path in paths(world, "git") {
        let made = Command::new("git")
            .args(["init", "-q"])
            .arg(root.join(path))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()?;

        assert!(made.status.success(), "git init failed");
    }

    for (path, text) in entries(world, "hooks") {
        let hook = root.join(path).join(".git/hooks/pre-commit");

        write_file(&hook, text.as_str().ok_or("hook text")?)?;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755))?;
    }

    for path in paths(world, "transcripts") {
        let dir = root.join(path).display().to_string();
        let folder: String = dir
            .chars()
            .map(|letter| {
                if letter.is_ascii_alphanumeric() {
                    letter
                } else {
                    '-'
                }
            })
            .collect();

        write_file(
            &config_dir.join("projects").join(folder).join("s.jsonl"),
            "{}\n",
        )?;
    }

    Ok(())
}

fn launch_vars(root: &Path, package: &Path, case: &Value) -> Vars {
    let at = |name: &str| root.join(name).display().to_string();
    let mut vars = Vars::from([
        ("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
        ("HOME".to_owned(), at("home")),
        ("XDG_CACHE_HOME".to_owned(), at("cache")),
        ("CLAUDE_CONFIG_DIR".to_owned(), at("claude-config")),
        (
            "OVERBRIDGE_AGY_SETTINGS".to_owned(),
            at("agy-settings.json"),
        ),
        ("OVERBRIDGE_ROOT".to_owned(), root.display().to_string()),
        ("OVERBRIDGE_HOOK_BIN".to_owned(), "/opt/ob-hook".to_owned()),
        ("OVERBRIDGE_OB".to_owned(), "/opt/ob".to_owned()),
        (
            "OVERBRIDGE_PACKAGE".to_owned(),
            package.display().to_string(),
        ),
        ("OVERBRIDGE_SELF".to_owned(), "/usr/bin/ob".to_owned()),
        ("GIT_CONFIG_GLOBAL".to_owned(), "/dev/null".to_owned()),
        ("GIT_CONFIG_NOSYSTEM".to_owned(), "1".to_owned()),
    ]);

    for (name, value) in entries(case, "env") {
        vars.insert(name.clone(), value.as_str().unwrap_or_default().to_owned());
    }

    vars
}

/// What one case's launch gave, in the shape the recorder keeps it (without the world).
fn launched(name: &str, case: &Value) -> Res<Value> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?.join("root");
    let package = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let vars = launch_vars(&root, &package, case);
    let ws = case.get("ws").and_then(Value::as_str).ok_or("ws")?;
    let extra: Vec<String> = paths(case, "extra")
        .into_iter()
        .map(str::to_owned)
        .collect();
    let config_dir = PathBuf::from(vars.get("CLAUDE_CONFIG_DIR").ok_or("config dir")?);

    std::fs::create_dir_all(&root)?;
    build(&root, case.get("world").ok_or("world")?, &config_dir)?;
    let env = Env {
        root: root.clone(),
        cwd: root.clone(),
        name: None,
    };
    let mux = Client::new(NoTmux, Options::default());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let lookup = vars.clone();
    let result = first_launch(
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
        ws,
        &extra,
        &vars,
    );
    let mut got = serde_json::Map::new();

    match result {
        Ok(launch) => got.insert("spec".to_owned(), launch.spawn_spec()),
        Err(fault) => got.insert("error".to_owned(), json!(fault.to_string())),
    };
    let files: serde_json::Map<String, Value> = KEPT
        .iter()
        .filter_map(|file| {
            std::fs::read_to_string(root.join(file))
                .ok()
                .map(|text| ((*file).to_owned(), json!(text)))
        })
        .collect();
    let mut hooks: Vec<String> =
        std::fs::read_dir(root.join(".overbridge/tmp").join(ws).join("git-hooks"))
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                entry
                    .ok()
                    .map(|found| found.file_name().to_string_lossy().into_owned())
            })
            .collect();

    hooks.sort();
    got.insert("files".to_owned(), Value::Object(files));
    got.insert("hooks".to_owned(), json!(hooks));
    got.insert("stderr".to_owned(), json!(String::from_utf8(err)?.trim()));
    let text = serde_json::to_string(&got)?
        .replace(&root.display().to_string(), "@ROOT@")
        .replace(&package.display().to_string(), "@PKG@");

    assert!(out.is_empty(), "{name} printed on stdout");

    Ok(serde_json::from_str(&text)?)
}

#[test]
fn every_world_launches_as_the_typescript_did() -> Res<()> {
    let golden: Value = serde_json::from_str(GOLDEN)?;

    for (name, case) in golden.as_object().ok_or("golden")? {
        let got = launched(name, case)?;
        let want: serde_json::Map<String, Value> = ["spec", "error", "files", "hooks", "stderr"]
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
