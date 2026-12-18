//! Replays `golden/read.json` (recorded from the TypeScript `findings ls|stats` over seeded stores, the clock fixed) and asserts the output and exit code.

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
    files: BTreeMap<String, Vec<String>>,
    code: i32,
    out: String,
}

type Res<T> = Result<T, Box<dyn Error>>;

const NOW_MS: u64 = 1_797_000_000_000;

#[test]
fn every_case_is_what_the_typescript_reader_printed() -> Res<()> {
    let cases: Vec<Case> = serde_json::from_str(&fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/read.json"
    ))?)?;

    assert_eq!(
        cases.len(),
        47,
        "a case was added or lost: record the new one from TypeScript"
    );

    for case in cases {
        let dir = tempfile::tempdir()?;
        let meta = dir.path().join(".overbridge");
        let findings = meta.join("findings");

        fs::create_dir_all(&findings)?;

        for (name, lines) in &case.files {
            fs::write(findings.join(name), format!("{}\n", lines.join("\n")))?;
        }
        let mut argv = vec!["findings".to_owned()];

        argv.extend(case.args.iter().cloned());
        let reply = run(
            &argv,
            &Env {
                meta: &meta,
                name: None,
                now_ms: NOW_MS,
            },
        )
        .ok_or("the reader was left to the caller")?;
        let want = if case.code == 0 {
            Reply {
                code: 0,
                stdout: case.out.clone(),
                stderr: String::new(),
            }
        } else {
            Reply {
                code: case.code,
                stdout: String::new(),
                stderr: case.out.clone(),
            }
        };

        assert_eq!(reply, want, "{}", case.name);
    }

    Ok(())
}
