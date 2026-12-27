use std::cell::RefCell;
use std::path::Path;

use ob_migrate::changelog::{ENTRIES, parse};
use ob_migrate::{Gates, Io, Migration, Paths, Release, auto, remember, run};
use pretty_assertions::assert_eq;
use rstest::rstest;

const OLD: (&str, &str) = (
    "old",
    "+++\ntitle = \"Old\"\ndescription = \"d\"\ndate = 2026-01-01\n[extra]\ngroup = \"added\"\n+++\n",
);
const NEW: (&str, &str) = (
    "new",
    "+++\ntitle = \"New\"\ndescription = \"d\"\ndate = 2026-02-01\n[extra]\ngroup = \"changed\"\nbreaking = true\n+++\n",
);

const WHATS_NEW: &str =
    "What's new:\n  - BREAKING: New\n  https://daviddudson.github.io/overbridge/changelog/\n";

fn migrate(root: &Path, entries: &[(&str, &str)], under_agent: bool, args: &[&str]) -> String {
    let said = RefCell::new(String::new());
    let line = |text: &str| said.borrow_mut().extend([text, "\n"]);
    let words: Vec<String> = std::iter::once("migrate")
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect();
    let paths = Paths {
        root: root.to_path_buf(),
        home: root.to_path_buf(),
    };
    let gates = Gates {
        next_major: false,
        under_agent,
    };
    let io = Io {
        out: &line,
        err: &line,
    };

    let release = Release {
        migrations: &[],
        entries,
    };

    assert_eq!(run(&paths, release, gates, &io, &words), 0);

    said.into_inner()
}

#[test]
fn every_entry_in_the_repo_is_valid() {
    let broken: Vec<_> = ENTRIES
        .iter()
        .filter_map(|(id, source)| parse(source).err().map(|why| (id, why.to_string())))
        .collect();

    assert_eq!(broken, []);
}

#[rstest]
#[case::no_front_matter("title = 1")]
#[case::no_group("+++\ntitle = \"t\"\ndescription = \"d\"\ndate = 2026-01-01\n[extra]\n+++\n")]
#[case::unknown_group(
    "+++\ntitle = \"t\"\ndescription = \"d\"\ndate = 2026-01-01\n[extra]\ngroup = \"new\"\n+++\n"
)]
#[case::unknown_key(
    "+++\ntitle = \"t\"\ndescription = \"d\"\ndate = 2026-01-01\nx = 1\n[extra]\ngroup = \"added\"\n+++\n"
)]
#[case::blank_title(
    "+++\ntitle = \" \"\ndescription = \"d\"\ndate = 2026-01-01\n[extra]\ngroup = \"added\"\n+++\n"
)]
#[case::no_date(
    "+++\ntitle = \"t\"\ndescription = \"d\"\ndate = 12:00:00\n[extra]\ngroup = \"added\"\n+++\n"
)]
fn a_bad_entry_is_refused(#[case] source: &str) {
    let _why = parse(source).unwrap_err();
}

#[test]
fn an_entry_is_announced_once() {
    let root = tempfile::tempdir().unwrap();

    // the first run cannot know what the user already had
    assert_eq!(
        migrate(root.path(), &[OLD], false, &[]),
        "nothing to migrate\n"
    );
    assert_eq!(
        migrate(root.path(), &[OLD, NEW], false, &[]),
        format!("nothing to migrate\n{WHATS_NEW}")
    );
    assert_eq!(
        migrate(root.path(), &[OLD, NEW], false, &[]),
        "nothing to migrate\n"
    );
}

#[rstest]
#[case::dry_run(false, &["--dry-run"])]
#[case::agent(true, &[])]
fn a_preview_announces_without_recording(#[case] under_agent: bool, #[case] args: &[&str]) {
    let root = tempfile::tempdir().unwrap();
    remember(root.path(), &[OLD]).unwrap();

    let first = migrate(root.path(), &[OLD, NEW], under_agent, args);
    let again = migrate(root.path(), &[OLD, NEW], under_agent, args);

    assert_eq!(first, format!("nothing to migrate\n{WHATS_NEW}"));
    assert_eq!(again, first);
}

#[test]
fn an_automatic_migration_keeps_what_was_seen() {
    let root = tempfile::tempdir().unwrap();
    remember(root.path(), &[OLD]).unwrap();
    let paths = Paths {
        root: root.path().to_path_buf(),
        home: root.path().to_path_buf(),
    };
    let quiet = |_: &str| {};
    let row = Migration {
        id: "a",
        summary: "s",
        guide: "g",
        gated: false,
        plan: |_| Ok(Vec::new()),
    };

    auto(
        &paths,
        &[row],
        false,
        || false,
        &Io {
            out: &quiet,
            err: &quiet,
        },
    );

    assert_eq!(
        migrate(root.path(), &[OLD, NEW], false, &[]),
        format!("nothing to migrate\n{WHATS_NEW}")
    );
}
