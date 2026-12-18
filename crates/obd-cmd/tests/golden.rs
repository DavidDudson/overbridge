//! `obd-cmd` against the TypeScript CLI's output: the files in `tests/golden` are what `overbridge` prints over the
//! fixture root there; change one by hand only when the intended output changes.

#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside a #[test] fn: a failure should abort the test with the error"
)]

use std::path::{Path, PathBuf};

use ob_cli::Env;
use obd_cmd::{Exit, Io, ROUTES, run};
use pretty_assertions::assert_eq;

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

/// What a command printed over a copy of the fixture root, and how it exited.
fn printed(args: &[&str]) -> (Exit, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();

    copy(&golden().join("root"), &root);
    let env = Env {
        cwd: root.clone(),
        root,
        name: Some("w".to_owned()),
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

/// A route added without a golden case would answer natively unchecked against TypeScript.
#[test]
fn every_route_has_a_golden_case() {
    let cased: Vec<&str> = CASES
        .iter()
        .filter_map(|(args, _)| args.first().copied())
        .chain(UNIT_GOLDEN)
        .collect();
    let missing: Vec<&&[&str]> = ROUTES
        .iter()
        .filter(|words| !words.iter().all(|word| cased.contains(word)))
        .collect();

    assert_eq!(missing, Vec::<&&[&str]>::new());
}
