//! The cases in `tests/assertions`, whose `expected.txt` files were recorded from the TypeScript gate
//! (`runAssertions` in `src/assertion-run.ts`) over the same diffs.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use super::{Deps, GateMode, Settings, run_assertions};
use pretty_assertions::assert_eq;
use serde_json::Value;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct Fake {
    diff: String,
    untracked: String,
    files: BTreeMap<String, String>,
    logs: RefCell<Vec<String>>,
}

impl Deps for Fake {
    fn git(&self, args: &[&str]) -> Option<String> {
        match args.first().copied() {
            Some("merge-base") => Some("abc123\n".to_owned()),
            Some("diff") => Some(self.diff.clone()),
            _ => Some(self.untracked.clone()),
        }
    }

    fn read_file(&self, path: &str) -> Option<String> {
        self.files.get(path).cloned()
    }

    fn log(&self, line: &str) {
        self.logs.borrow_mut().push(line.to_owned());
    }
}

fn text(case: &Value, key: &str) -> String {
    case.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn replay(dir: &Path) -> Result<String, Box<dyn std::error::Error>> {
    let case: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("case.json"))?)?;
    let mode = match text(&case, "mode").as_str() {
        "fail" => GateMode::Fail,
        "warn" => GateMode::Warn,
        _ => GateMode::Off,
    };
    let helpers = case
        .get("helpers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|word| word.as_str().map(str::to_owned))
        .collect();
    let files = case
        .get("files")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(path, body)| body.as_str().map(|body| (path.clone(), body.to_owned())))
        .collect();
    let fake = Fake {
        diff: text(&case, "diff"),
        untracked: text(&case, "untracked"),
        files,
        logs: RefCell::new(Vec::new()),
    };
    let settings = Settings {
        base: "origin/main".to_owned(),
        mode,
        helpers,
    };
    let code = run_assertions(&settings, &fake);

    Ok(format!("{}\nexit {code}\n", fake.logs.borrow().join("\n")))
}

#[test]
fn every_case_prints_what_typescript_printed() -> TestResult {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/assertions");
    let mut cases: Vec<_> = std::fs::read_dir(&root)?
        .map(|entry| entry.map(|found| found.path()))
        .collect::<Result<_, _>>()?;
    cases.sort();

    assert_eq!(cases.len(), 12, "the recorded cases");
    for dir in cases {
        let expected = std::fs::read_to_string(dir.join("expected.txt"))?;

        assert_eq!(replay(&dir)?, expected, "case {}", dir.display());
    }

    Ok(())
}
