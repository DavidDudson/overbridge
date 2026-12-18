//! Every case in `golden/cases.json` was recorded from the removed TypeScript command: it ran over a fixture meta folder, and the case holds
//! the arguments, the findings file before, what it printed, how it exited and the files after (the clock's `at` as `<now>`).

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;

use ob_findings::{Env, Reply, run};
use pretty_assertions::assert_eq;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    args: Vec<String>,
    seed: Option<Vec<String>>,
    ws: Option<String>,
    code: i32,
    stdout: String,
    stderr: String,
    after: BTreeMap<String, String>,
}

type Res<T> = Result<T, Box<dyn Error>>;

const NOW_MS: u64 = 1_797_000_000_000;

fn lay_out(meta: &std::path::Path, case: &Case) -> Res<()> {
    let lines = case.seed.as_deref().unwrap_or_default();

    if lines.is_empty() {
        return Ok(());
    }
    let dir = meta.join("findings");
    let name = case
        .after
        .keys()
        .next()
        .ok_or("a seeded case with no file after")?;
    let ws = serde_json::to_string(case.ws.as_deref().unwrap_or("w"))?;

    fs::create_dir_all(&dir)?;
    let body: Vec<String> = lines
        .iter()
        .map(|line| line.replace("\"ws\":\"w\"", &format!("\"ws\":{ws}")))
        .collect();

    fs::write(dir.join(name), format!("{}\n", body.join("\n")))?;

    Ok(())
}

fn left_behind(meta: &std::path::Path) -> Res<BTreeMap<String, String>> {
    let mut found = BTreeMap::new();
    let dir = meta.join("findings");

    if !dir.exists() {
        return Ok(found);
    }

    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("a name that is not utf-8")?
            .to_owned();

        found.insert(
            name,
            fs::read_to_string(&path)?.replace(&format!("\"at\":{NOW_MS}"), "\"at\":\"<now>\""),
        );
    }

    Ok(found)
}

#[test]
fn every_case_is_what_the_typescript_command_did() -> Res<()> {
    let cases: Vec<Case> = serde_json::from_str(&fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/cases.json"
    ))?)?;

    assert_eq!(
        cases.len(),
        111,
        "a case was added or lost: record the new one from TypeScript"
    );

    for case in cases {
        let dir = tempfile::tempdir()?;
        let meta = dir.path().join(".overbridge");

        fs::create_dir_all(&meta)?;
        lay_out(&meta, &case)?;

        let mut argv = vec!["findings".to_owned()];

        argv.extend(case.args.iter().cloned());
        let reply = run(
            &argv,
            &Env {
                meta: &meta,
                name: case.ws.as_deref(),
                now_ms: NOW_MS,
            },
        );

        assert_eq!(
            reply,
            Some(Reply {
                code: case.code,
                stdout: case.stdout.clone(),
                stderr: case.stderr.clone()
            }),
            "{}",
            case.name
        );
        assert_eq!(left_behind(&meta)?, case.after, "{}: files", case.name);
    }

    Ok(())
}

#[test]
fn a_word_it_does_not_serve_is_left_to_the_caller() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let env = Env {
        meta: dir.path(),
        name: Some("w"),
        now_ms: NOW_MS,
    };

    for words in [
        vec!["findings", "ls"],
        vec!["findings", "stats", "--json"],
        vec!["findings", "ingest"],
        vec!["findings"],
        vec!["history", "taxonomy"],
    ] {
        let argv: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();

        assert_eq!(run(&argv, &env), None, "{words:?}");
    }
}
