//! `review outcome` against what the TypeScript CLI wrote over one fixture folder: `tests/golden/review-outcome.json`.
//!
//! A case recorded with no `code` is one TypeScript fails: this port answers nothing for it (`Exit::Fallback`) and writes nothing.

use std::path::Path;

use ob_cli::Env;
use pretty_assertions::assert_eq;
use serde_json::Value;

use super::run_as;
use crate::{Exit, Io};

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/review-outcome.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect("text")
}

fn read(root: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(root.join(".overbridge").join(name)).ok()
}

#[test]
fn outcomes_write_what_typescript_wrote() {
    let golden = golden();

    for case in golden["cases"].as_array().expect("cases") {
        let root = tempfile::tempdir().expect("root");
        let (rev, cwd) = (root.path().join("rev"), root.path().join("cwd"));

        for dir in [&rev, &cwd, &root.path().join(".overbridge/progress")] {
            std::fs::create_dir_all(dir).expect("dir");
        }
        std::fs::write(rev.join("plan.json"), text(&golden, "plan")).expect("plan");
        std::fs::write(rev.join("aggregate.json"), text(&golden, "aggregate")).expect("aggregate");
        std::fs::write(
            root.path().join(".overbridge/progress/alpha.json"),
            text(&golden, "progress"),
        )
        .expect("facts");

        let env = Env {
            root: root.path().to_path_buf(),
            cwd,
            name: Some("alpha".to_owned()),
        };
        let mut args = vec!["outcome", rev.to_str().expect("path")];
        args.extend(
            case["args"]
                .as_array()
                .expect("args")
                .iter()
                .map(|word| word.as_str().expect("word")),
        );
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run_as(
            &env,
            &args,
            &mut Io {
                now_ms: golden["now"].as_u64().expect("now"),
                out: &mut out,
                err: &mut err,
            },
            &|| false,
        );
        let wanted = |key: &str| case[key].as_str().map(str::to_owned);

        assert_eq!(
            read(root.path(), "history/alpha.jsonl"),
            wanted("history"),
            "{args:?}"
        );
        assert_eq!(
            read(root.path(), "findings/alpha.jsonl"),
            wanted("findings"),
            "{args:?}"
        );
        assert_eq!(
            read(root.path(), "progress/alpha.json"),
            wanted("progress"),
            "{args:?}"
        );

        if case["code"].is_null() {
            assert_eq!(exit, Exit::Fallback, "{args:?}");
        } else {
            assert_eq!(exit, Exit::Code(0), "{args:?}");
            assert_eq!(
                String::from_utf8(out).expect("utf8"),
                format!("{}\n", text(case, "out")),
                "{args:?}"
            );
        }
    }
}
