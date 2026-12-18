//! Replays `golden/cases.json`, recorded from the TypeScript `guard` command; cases for words this crate does not serve are skipped.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use ob_guardprop::{Env, run};
use pretty_assertions::assert_eq;
use serde::Deserialize;
use serde_json::Value;

const SERVED: [&str; 6] = ["ls", "show", "propose", "draft", "apply", "reject"];
const FIXED_ID: &str = "0123456789abcdef0123456789abcdef";
const PLACEHOLDER: &str = concat!("{", "dir", "}");
const SERVED_CASES: usize = 61;

/// What the user answers when asked; the cases run one after the other in a single test.
static ANSWER: AtomicBool = AtomicBool::new(false);

type Res<Item> = Result<Item, Box<dyn Error>>;

#[derive(Debug, Deserialize)]
struct Golden {
    now: i64,
    #[serde(rename = "defaultWorld")]
    default_world: BTreeMap<String, Value>,
    cases: Vec<Case>,
}

/// What the case says about the terminal.
#[derive(Debug, Deserialize)]
struct Terminal {
    interactive: bool,
    confirm: bool,
}

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    argv: Vec<String>,
    ws: Option<String>,
    admin: bool,
    #[serde(rename = "underAgent")]
    under_agent: bool,
    #[serde(flatten)]
    terminal: Terminal,
    config: Option<String>,
    proposals: Option<BTreeMap<String, Value>>,
    extra: BTreeMap<String, String>,
    files: BTreeMap<String, String>,
    code: i32,
    text: String,
    changed: BTreeMap<String, Option<String>>,
}

fn answer(_question: &str) -> bool {
    ANSWER.load(Ordering::SeqCst)
}

fn fixed_id() -> String {
    FIXED_ID.to_owned()
}

/// Every stored proposal and the config, by path under the case folder.
fn snapshot(dir: &Path) -> Res<BTreeMap<String, String>> {
    let mut files = BTreeMap::new();
    let proposals = dir.join("meta").join("proposals");

    if proposals.is_dir() {
        for entry in fs::read_dir(&proposals)? {
            let path = entry?.path();

            files.insert(
                format!(
                    "meta/proposals/{}",
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or_default()
                ),
                fs::read_to_string(&path)?,
            );
        }
    }
    if let Ok(text) = fs::read_to_string(dir.join("config.yml")) {
        files.insert("config.yml".to_owned(), text);
    }

    Ok(files)
}

fn write_world(dir: &Path, case: &Case, default_world: &BTreeMap<String, Value>) -> Res<()> {
    let proposals = dir.join("meta").join("proposals");

    fs::create_dir_all(&proposals)?;
    for (id, proposal) in case.proposals.as_ref().unwrap_or(default_world) {
        fs::write(
            proposals.join(format!("{id}.json")),
            format!("{}\n", serde_json::to_string_pretty(proposal)?),
        )?;
    }
    for (name, text) in &case.extra {
        fs::write(proposals.join(name), text)?;
    }
    if let Some(config) = &case.config {
        fs::write(dir.join("config.yml"), config)?;
    }
    for (name, text) in &case.files {
        fs::write(dir.join(name), text)?;
    }

    Ok(())
}

#[test]
fn the_served_words_print_what_typescript_printed() -> Res<()> {
    let golden: Golden = serde_json::from_str(include_str!("golden/cases.json"))?;
    let mut served = 0_usize;

    for case in &golden.cases {
        let dir = tempfile::tempdir()?;
        let shown_dir = dir.path().display().to_string();
        let argv: Vec<String> = case
            .argv
            .iter()
            .map(|word| word.replace("{dir}", &shown_dir))
            .collect();

        if !argv
            .first()
            .is_some_and(|word| SERVED.contains(&word.as_str()))
        {
            continue;
        }
        write_world(dir.path(), case, &golden.default_world)?;
        let meta = dir.path().join("meta");
        let config = dir.path().join("config.yml");
        ANSWER.store(case.terminal.confirm, Ordering::SeqCst);
        let before = snapshot(dir.path())?;
        let env = Env {
            meta: &meta,
            config_file: &config,
            now_ms: golden.now,
            ws: case.ws.as_deref(),
            admin: case.admin,
            under_agent: case.under_agent,
            new_id: fixed_id,
            interactive: case.terminal.interactive,
            confirm: answer,
        };
        let reply =
            run(&argv, &env).ok_or_else(|| format!("{}: a served word replies", case.name))?;
        let printed = if reply.code == 0 {
            &reply.stdout
        } else {
            &reply.stderr
        };
        let want = if case.text.is_empty() {
            String::new()
        } else {
            format!("{}\n", case.text)
        };

        assert_eq!(reply.code, case.code, "{}: exit code", case.name);
        assert_eq!(
            printed.replace(&shown_dir, PLACEHOLDER),
            want,
            "{}: text",
            case.name
        );
        let after = snapshot(dir.path())?;
        let changed: BTreeMap<String, String> = after
            .iter()
            .filter(|(path, text)| before.get(*path) != Some(*text))
            .map(|(path, text)| (path.clone(), text.clone()))
            .collect();
        let want_changed: BTreeMap<String, String> = case
            .changed
            .iter()
            .filter_map(|(path, text)| Some((path.clone(), text.clone()?)))
            .collect();

        assert_eq!(changed, want_changed, "{}: files changed", case.name);
        served += 1;
    }
    assert_eq!(
        served, SERVED_CASES,
        "every golden case of a served word is replayed"
    );

    Ok(())
}
