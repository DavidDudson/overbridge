//! `review stats` over one fixture meta folder against `tests/golden/review-stats.json`.
//!
//! The recorded clock is 2026-12-11, the findings' time; history records are older than any window but the
//! largest.

use std::path::{Path, PathBuf};

use ob_env::Env;
use pretty_assertions::assert_eq;
use serde_json::Value;

use super::run_as;
use ob_cmd::{Exit, Io};

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/review-stats.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
}

fn fixture(golden: &Value) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("root");

    for (name, text) in golden["files"].as_object().expect("files") {
        let path: PathBuf = root.path().join(".overbridge").join(name);

        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text.as_str().expect("text")).expect("file");
    }

    root
}

/// What was recorded, as a printed line: the recording drops the final newline, and a stream with nothing is empty.
fn line(text: &Value) -> String {
    let text = text.as_str().expect("text");

    if text.is_empty() {
        String::new()
    } else {
        format!("{text}\n")
    }
}

#[test]
fn stats_print_what_typescript_printed() {
    let golden = golden();
    let root = fixture(&golden);
    let env = Env {
        root: root.path().to_path_buf(),
        cwd: root.path().to_path_buf(),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    for case in golden["cases"].as_array().expect("cases") {
        let mut args = vec!["stats"];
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
            (
                ob_provider::registry![],
                crate::testkit::REVIEWERS,
                ob_provider_github_run::FORGE,
            ),
            &args,
            &mut Io {
                now_ms: golden["now"].as_u64().expect("now"),
                out: &mut out,
                err: &mut err,
            },
            &|| false,
        );

        assert_eq!(
            exit,
            Exit::Code(i32::try_from(case["code"].as_i64().expect("code")).expect("code")),
            "{args:?}"
        );
        assert_eq!(
            String::from_utf8(out).expect("utf8"),
            line(&case["out"]),
            "{args:?}"
        );
        assert_eq!(
            String::from_utf8(err).expect("utf8"),
            line(&case["err"]),
            "{args:?}"
        );
    }
}
