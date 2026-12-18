//! Replays `golden/cases.json`: the output of the removed TypeScript `guard` command over fixture folders (arguments, files before
//! and after, exit code, text). Cases for words this crate does not serve yet are skipped, and the count of those served is pinned.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::Path;

use ob_guardprop::{Env, run};
use pretty_assertions::assert_eq;
use serde::Deserialize;
use serde_json::Value;

const SERVED: [&str; 2] = ["ls", "show"];
const PLACEHOLDER: &str = concat!("{", "dir", "}");
const SERVED_CASES: usize = 12;

type Res<Item> = Result<Item, Box<dyn Error>>;

#[derive(Debug, Deserialize)]
struct Golden {
    now: i64,
    #[serde(rename = "defaultWorld")]
    default_world: BTreeMap<String, Value>,
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    argv: Vec<String>,
    config: Option<String>,
    proposals: Option<BTreeMap<String, Value>>,
    extra: BTreeMap<String, String>,
    files: BTreeMap<String, String>,
    code: i32,
    text: String,
    changed: BTreeMap<String, Option<String>>,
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
        let env = Env {
            meta: &meta,
            config_file: &config,
            now_ms: golden.now,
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
        assert!(
            case.changed.is_empty(),
            "{}: a read-only word changes nothing",
            case.name
        );
        served += 1;
    }
    assert_eq!(
        served, SERVED_CASES,
        "every golden case of a served word is replayed"
    );

    Ok(())
}
