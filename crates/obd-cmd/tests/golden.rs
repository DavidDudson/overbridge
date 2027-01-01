//! `obd-cmd` against the TypeScript CLI's output: the files in `tests/golden` are what `overbridge` prints over the
//! fixture root there; change one by hand only when the intended output changes.

#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside a #[test] fn: a failure should abort the test with the error"
)]

use std::path::{Path, PathBuf};

use ob_env::Env;
use obd_cmd::{Exit, Io, ROUTES, run};
use pretty_assertions::assert_eq;

const PROVIDERS: ob_provider::Registry = ob_provider::registry![
    ob_provider_rust::PROVIDER,
    ob_provider_nx::PROVIDER,
    ob_provider_typescript::PROVIDER,
];

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();

    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());

        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn view_of(root: &Path) -> serde_json::Value {
    let read = |name: &str| {
        std::fs::read_to_string(root.join(".overbridge").join(name))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
    };

    serde_json::json!({
        "pressure": read("pressure.json"),
        "priority": read("cpu-priority.json"),
        "watch": read("watch-status.json"),
    })
}

/// What a command printed over a copy of the fixture root, and how it exited.
fn printed(args: &[&str]) -> (Exit, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();

    copy(&golden().join("root"), &root);
    let env = Env {
        cwd: root.clone(),
        root: root.clone(),
        name: Some("w".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let words: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run(
        &env,
        &words,
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
        &|| None,
        ((&|| Some(view_of(&root)), &|| None), PROVIDERS),
    );

    (
        exit,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn want(file: &str) -> String {
    std::fs::read_to_string(golden().join(file)).unwrap()
}

/// The commands the golden files cover, as the arguments and the file holding what TypeScript prints.
const CASES: &[(&[&str], &str)] = &[
    (&["priority"], "priority.txt"),
    (&["priority", "--json"], "priority-json.txt"),
    (&["reclaim"], "reclaim.txt"),
    (&["reclaim", "--json"], "reclaim-json.txt"),
    (&["reclaim", "resume"], "reclaim-resume.txt"),
];

/// Routes whose output depends on the live process list: their goldens are unit tests over a fixed snapshot (`src/usage.rs`).
const UNIT_GOLDEN: [&str; 2] = ["usage", "reap"];

#[test]
fn commands_print_what_typescript_prints() {
    for (args, file) in CASES {
        assert_eq!(
            printed(args),
            (Exit::Code(0), want(file), String::new()),
            "{args:?}"
        );
    }
}

/// The `watch` cases: what TypeScript printed and left in `state.json`, each over a fresh copy of `watch-root` (none for an empty root).
#[test]
fn watch_words_print_and_write_what_typescript_does() {
    let golden_file: serde_json::Value = serde_json::from_str(&want("watch.json")).unwrap();
    let now_ms = 1_700_000_000_000;

    for case in golden_file["cases"].as_array().unwrap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let empty = case["empty"].as_bool().unwrap_or(false);

        if !empty {
            copy(&golden().join("watch-root"), &root);
        }
        let env = Env {
            cwd: root.clone(),
            root: root.clone(),
            name: Some("w".to_owned()),
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let words: Vec<String> = case["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|word| word.as_str().unwrap().to_owned())
            .collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env,
            &words,
            &mut Io {
                now_ms,
                out: &mut out,
                err: &mut err,
            },
            &|| None,
            ((&|| Some(view_of(&root)), &|| None), PROVIDERS),
        );
        let printed = format!(
            "{}{}",
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap()
        );

        assert_eq!(
            (exit, printed.trim_end()),
            (
                Exit::Code(i32::try_from(case["code"].as_i64().unwrap()).unwrap()),
                case["out"].as_str().unwrap().trim_end()
            ),
            "{words:?}"
        );

        if let Some(state) = case["state"].as_str() {
            let text = std::fs::read_to_string(root.join(".overbridge/state.json")).unwrap();
            let written: serde_json::Value = serde_json::from_str(&text).unwrap();

            assert_eq!(written.to_string(), state, "{words:?}");
        }
    }
}

/// A route added without a golden case would answer natively unchecked against TypeScript.
#[test]
fn every_route_has_a_golden_case() {
    let watch: serde_json::Value = serde_json::from_str(&want("watch.json")).unwrap();
    let watched: Vec<Vec<String>> = watch["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|case| {
            case["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|word| word.as_str().unwrap().to_owned())
                .collect()
        })
        .collect();
    let cased: Vec<Vec<String>> = CASES
        .iter()
        .map(|(args, _)| args.iter().map(|word| (*word).to_owned()).collect())
        .chain(watched)
        .collect();
    let missing: Vec<&&[&str]> = ROUTES
        .iter()
        .filter(|words| !UNIT_GOLDEN.contains(&words[0]))
        .filter(|words| {
            !cased.iter().any(|case| {
                words
                    .iter()
                    .zip(case)
                    .filter(|(want, have)| *want == have)
                    .count()
                    == words.len()
            })
        })
        .collect();

    assert_eq!(missing, Vec::<&&[&str]>::new());
}
