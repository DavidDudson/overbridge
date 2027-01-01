//! Cargo scoping: which packages a set of changes reaches, and what then runs.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::json;

use super::cargo::{Reach, command, commands, reach, split};
use super::{ChangedPlan, Deps, StepKind, StepResult, check_changed};

const WORDS: ob_shellview::Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

/// `base` is used by `mid`, `mid` by `top`; `lone` stands alone; `root` sits at the workspace root.
fn metadata() -> String {
    let package = |name: &str, dir: &str, needs: &[&str]| {
        json!({
            "name": name,
            "manifest_path": format!("/ws{dir}/Cargo.toml"),
            "dependencies": needs.iter().map(|on| json!({ "path": format!("/ws/crates/{on}") })).collect::<Vec<_>>(),
        })
    };

    format!(
        "warning: noise\n{}",
        json!({
            "workspace_root": "/ws",
            "packages": [
                package("base", "/crates/base", &[]),
                package("mid", "/crates/mid", &["base"]),
                package("top", "/crates/top", &["mid"]),
                package("lone", "/crates/lone", &[]),
                package("root", "", &[]),
            ],
        })
    )
}

fn names(list: &[&str]) -> Reach {
    Reach::Packages(
        list.iter()
            .map(|name| (*name).to_owned())
            .collect::<BTreeSet<_>>(),
    )
}

fn everything(file: &str) -> Reach {
    Reach::All(format!("{file} is in no package"))
}

#[rstest]
#[case::dependents(&["crates/base/src/lib.rs"], names(&["base", "mid", "top"]))]
#[case::leaf(&["crates/top/tests/golden/a.json", "crates/lone/Cargo.toml"], names(&["lone", "top"]))]
#[case::root_package(&["src/main.rs"], names(&["root"]))]
#[case::nothing(&[], Reach::Nothing)]
#[case::every_package(
    &["crates/base/src/lib.rs", "crates/lone/src/lib.rs", "src/main.rs"],
    Reach::All("every package is reached".to_owned())
)]
#[case::lockfile(&["crates/lone/src/lib.rs", "Cargo.lock"], everything("Cargo.lock"))]
#[case::proto(&["proto/tools.json"], everything("proto/tools.json"))]
#[case::schema(&["config.schema.json"], everything("config.schema.json"))]
#[case::justfile(&["justfile"], everything("justfile"))]
#[case::sibling_prefix(&["crates/base-extra/x.rs"], everything("crates/base-extra/x.rs"))]
fn changes_reach_packages(#[case] changed: &[&str], #[case] expected: Reach) {
    let changed: Vec<String> = changed.iter().map(|file| (*file).to_owned()).collect();

    let reaches = [("skills/**".to_owned(), vec!["a".to_owned()])];

    assert_eq!(reach(&metadata(), &changed, &reaches), expected);
}

#[rstest]
#[case::scoped(names(&["a", "b"]), Some("just all"), Some("cargo test -p a -p b"))]
#[case::full_own(Reach::All("why".to_owned()), Some("just all"), Some("just all"))]
#[case::full_template(Reach::All("why".to_owned()), None, Some("cargo test --workspace"))]
#[case::nothing(Reach::Nothing, Some("just all"), None)]
fn a_command_follows_the_reach(
    #[case] reached: Reach,
    #[case] full: Option<&str>,
    #[case] expected: Option<&str>,
) {
    let got = command("cargo test {packages}", &reached, full);

    assert_eq!(got.as_deref(), expected);
}

#[rstest]
#[case::each("cargo test -p a -p b --locked", None, &["a: cargo test -p a --locked", "b: cargo test -p b --locked"])]
#[case::attached_forms("cargo nextest run --package=a -pb --cargo-profile ci", None, &["a: cargo nextest run -p a --cargo-profile ci", "b: cargo nextest run -p b --cargo-profile ci"])]
#[case::clippy_keeps_its_tail("cargo clippy -p a -p b -- -D warnings", None, &["a: cargo clippy -p a -- -D warnings", "b: cargo clippy -p b -- -D warnings"])]
#[case::dependents_together("cargo test -p a -p b -p c", Some(&["b"][..]), &["b: cargo test -p b", "dependents: cargo test -p a -p c"])]
#[case::one_package("cargo test -p a", None, &[])]
#[case::none_direct("cargo test -p a -p b", Some(&[][..]), &[])]
#[case::name_filter("cargo test -p a -p b parses", None, &[])]
#[case::target_selector("cargo test -p a -p b --test cli", None, &[])]
#[case::filterset("cargo nextest run -p a -p b -E all()", None, &[])]
#[case::harness_args("cargo test -p a -p b -- --nocapture", None, &[])]
#[case::glob("cargo test -p ob-* -p b", None, &[])]
#[case::build("cargo build -p a -p b", None, &[])]
#[case::features("cargo test -p a -p b --features x", None, &[])]
#[case::short_features("cargo test -p a -p b -F x", None, &[])]
#[case::not_cargo("nx run-many -p a -p b", None, &[])]
fn a_command_splits_per_package(
    #[case] line: &str,
    #[case] direct: Option<&[&str]>,
    #[case] expected: &[&str],
) {
    let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
    let direct = direct.map(|names| names.iter().map(|name| (*name).to_owned()).collect());
    let got: Vec<String> = split(&words, direct.as_ref())
        .into_iter()
        .flatten()
        .map(|part| format!("{}: {}", part.label, part.words.join(" ")))
        .collect();

    assert_eq!(got, expected);
}

#[test]
fn a_changed_run_splits_the_changed_packages_from_their_dependents() {
    let plan = ChangedPlan {
        vocabulary: WORDS,
        repo: "repo".to_owned(),
        base: "origin/main".to_owned(),
        targets: vec!["test".to_owned()],
        nx: false,
        commands: BTreeMap::new(),
        split: None,
        test_args: None,
        cargo: BTreeMap::from([("test".to_owned(), "cargo test {packages}".to_owned())]),
        changed: Some(vec!["crates/base/src/lib.rs".to_owned()]),
        reach: Vec::new(),
        full_suite: Vec::new(),
        per_package: true,
        lint: None,
    };
    let fake = Fake {
        list_code: 0,
        ran: RefCell::new(Vec::new()),
    };

    assert_eq!(check_changed(&plan, &fake), 0);
    assert_eq!(
        *fake.ran.borrow(),
        ["cargo test -p base", "cargo test -p mid -p top"]
    );
}

#[test]
fn a_repo_replaces_or_drops_a_default_command_per_target() {
    let own = BTreeMap::from([
        (
            "test".to_owned(),
            Some("cargo nextest run {packages}".to_owned()),
        ),
        ("typecheck".to_owned(), None),
    ]);
    let expected = BTreeMap::from([("test".to_owned(), "cargo nextest run {packages}".to_owned())]);

    assert_eq!(commands(own), expected);
}

/// Answers the metadata listing and records every command run.
struct Fake {
    list_code: i32,
    ran: RefCell<Vec<String>>,
}

impl Deps for Fake {
    fn step(&self, cmd: &[String], kind: StepKind) -> StepResult {
        match kind {
            StepKind::List => {}
            StepKind::Target => self.ran.borrow_mut().push(cmd.join(" ")),
            StepKind::FullTarget => self
                .ran
                .borrow_mut()
                .push(format!("full: {}", cmd.join(" "))),
        }

        StepResult {
            code: if kind == StepKind::List {
                self.list_code
            } else {
                0
            },
            output: metadata(),
            ..StepResult::default()
        }
    }

    fn log(&self, _line: &str) {}
}

#[rstest]
#[case::scoped(0, Some(&["crates/lone/src/lib.rs"][..]), &["just lint", "cargo test -p lone"])]
#[case::unchanged(0, Some(&[][..]), &["just lint"])]
#[case::no_git(0, None, &["just lint", "full: just test"])]
#[case::no_metadata(101, Some(&["crates/lone/src/lib.rs"][..]), &["just lint", "full: just test"])]
fn a_cargo_run_scopes_only_its_targets(
    #[case] list_code: i32,
    #[case] changed: Option<&[&str]>,
    #[case] expected: &[&str],
) {
    let map = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, word)| ((*key).to_owned(), (*word).to_owned()))
            .collect()
    };
    let plan = ChangedPlan {
        vocabulary: WORDS,
        repo: "repo".to_owned(),
        base: "origin/main".to_owned(),
        targets: vec!["lint".to_owned(), "test".to_owned()],
        nx: false,
        commands: map(&[("lint", "just lint"), ("test", "just test")]),
        split: None,
        test_args: None,
        cargo: map(&[("test", "cargo test {packages}")]),
        changed: changed.map(|files| files.iter().map(|file| (*file).to_owned()).collect()),
        reach: Vec::new(),
        full_suite: Vec::new(),
        per_package: false,
        lint: None,
    };
    let fake = Fake {
        list_code,
        ran: RefCell::new(Vec::new()),
    };

    assert_eq!(check_changed(&plan, &fake), 0);
    assert_eq!(*fake.ran.borrow(), expected);
}

#[rstest]
#[case::unmapped_beside_a_leaf(Some(&["Cargo.lock", "crates/lone/src/lib.rs"][..]), &["cargo test -p lone"])]
#[case::unmapped_beside_a_base(Some(&["Cargo.lock", "crates/base/src/lib.rs"][..]), &["cargo test -p base -p mid -p top"])]
#[case::every_package(
    Some(&["crates/base/src/lib.rs", "crates/lone/src/lib.rs", "src/main.rs"][..]),
    &["cargo test -p base -p lone -p root"]
)]
#[case::only_unmapped(Some(&["Cargo.lock"][..]), &[])]
#[case::no_git(None, &["full: just test"])]
fn a_full_suite_recipe_is_narrowed(#[case] changed: Option<&[&str]>, #[case] expected: &[&str]) {
    let plan = ChangedPlan {
        vocabulary: WORDS,
        repo: "repo".to_owned(),
        base: "origin/main".to_owned(),
        targets: vec!["test".to_owned()],
        nx: false,
        commands: BTreeMap::from([("test".to_owned(), "just test".to_owned())]),
        split: None,
        test_args: None,
        cargo: BTreeMap::from([("test".to_owned(), "cargo test {packages}".to_owned())]),
        changed: changed.map(|files| files.iter().map(|file| (*file).to_owned()).collect()),
        reach: Vec::new(),
        full_suite: vec!["test".to_owned()],
        per_package: false,
        lint: None,
    };
    let fake = Fake {
        list_code: 0,
        ran: RefCell::new(Vec::new()),
    };

    assert_eq!(check_changed(&plan, &fake), 0);
    assert_eq!(*fake.ran.borrow(), expected);
}
