#![expect(clippy::unnecessary_wraps, reason = "the signature of a plan")]

use std::cell::{Cell, RefCell};
use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::Path;
use std::sync::Barrier;

use ob_migrate::{Change, Gates, Io, MigrateError, Migration, Paths, Release, auto, run};
use pretty_assertions::assert_eq;

fn row(id: &'static str, plan: fn(&Paths) -> Result<Vec<Change>, MigrateError>) -> Migration {
    Migration {
        id,
        summary: "rewrite settings",
        guide: "https://example.test/guide",
        gated: false,
        plan,
    }
}

/// Appends `word` to `<root>/log`, so the order of a run shows.
fn append(paths: &Paths, word: &str) -> Vec<Change> {
    let path = paths.root.join("log");
    let contents = fs::read_to_string(&path).unwrap_or_default() + word;

    vec![Change::Write { path, contents }]
}

fn first(paths: &Paths) -> Result<Vec<Change>, MigrateError> {
    Ok(append(paths, "1"))
}

fn second(paths: &Paths) -> Result<Vec<Change>, MigrateError> {
    Ok(append(paths, "2"))
}

/// Rewrites a file and removes a link, then writes under a file, which fails.
fn broken(paths: &Paths) -> Result<Vec<Change>, MigrateError> {
    let write = |name: &str| Change::Write {
        path: paths.root.join(name),
        contents: "new".to_owned(),
    };

    Ok(vec![
        write("kept"),
        write("created"),
        Change::Remove {
            path: paths.root.join("link"),
        },
        // a file only once the second change ran, so this fails after the others applied
        write("created/under-a-file"),
    ])
}

fn by_hand(_: &Paths) -> Result<Vec<Change>, MigrateError> {
    Ok(vec![Change::Manual {
        step: "move the file".to_owned(),
    }])
}

const OPEN: Gates = Gates {
    next_major: false,
    under_agent: false,
};

fn migrate(root: &Path, list: &[Migration], gates: Gates, args: &[&str]) -> (i32, String) {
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
    let code = run(
        &paths,
        Release {
            migrations: list,
            entries: &[],
        },
        gates,
        &Io {
            out: &line,
            err: &line,
        },
        &words,
    );
    let text = said.borrow().replace(&*root.to_string_lossy(), "<root>");

    (code, text)
}

fn read(root: &Path, name: &str) -> Option<String> {
    fs::read_to_string(root.join(name)).ok()
}

#[test]
fn applies_in_order_once() {
    let dir = tempfile::tempdir().unwrap();
    let list = [row("a", first), row("b", second)];

    let one = migrate(dir.path(), &list, OPEN, &[]);
    let two = migrate(dir.path(), &list, OPEN, &[]);

    assert_eq!(
        one,
        (
            0,
            "applied a: rewrite settings\napplied b: rewrite settings\n".to_owned()
        )
    );
    assert_eq!(two, (0, "nothing to migrate\n".to_owned()));
    assert_eq!(read(dir.path(), "log").as_deref(), Some("12"));
}

#[test]
fn dry_run_lists_changes_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let under_agent = Gates {
        under_agent: true,
        ..OPEN
    };

    let seen = migrate(
        dir.path(),
        &[row("a", first), row("b", by_hand)],
        under_agent,
        &["--dry-run"],
    );

    assert_eq!(
        seen,
        (
            0,
            "pending a: rewrite settings\n  would write <root>/log\npending b: rewrite settings\n  manual step: move the file\n  guide: https://example.test/guide\n"
                .to_owned()
        )
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_failure_puts_everything_back_and_stays_pending() {
    let dir = tempfile::tempdir().unwrap();

    fs::write(dir.path().join("kept"), "old").unwrap();
    symlink("kept", dir.path().join("link")).unwrap();

    let (code, said) = migrate(dir.path(), &[row("a", broken), row("b", first)], OPEN, &[]);

    assert_eq!(code, 1);
    assert!(
        said.starts_with("overbridge: migration a failed and changed nothing: "),
        "{said}"
    );
    assert!(
        said.ends_with("guide: https://example.test/guide\n"),
        "{said}"
    );
    assert_eq!(read(dir.path(), "kept").as_deref(), Some("old"));
    assert_eq!(read(dir.path(), "created"), None);
    assert_eq!(
        fs::read_link(dir.path().join("link")).unwrap(),
        Path::new("kept")
    );
    assert_eq!(read(dir.path(), "log"), None);
    assert_eq!(read(dir.path(), ".overbridge/migrations.json"), None);
}

#[test]
fn a_manual_step_prints_with_its_guide() {
    let dir = tempfile::tempdir().unwrap();

    let seen = migrate(dir.path(), &[row("a", by_hand)], OPEN, &[]);

    assert_eq!(
        seen,
        (
            0,
            "applied a: rewrite settings\n  manual step: move the file\n  guide: https://example.test/guide\n"
                .to_owned()
        )
    );
}

#[test]
fn a_gated_migration_waits_for_the_gate() {
    let dir = tempfile::tempdir().unwrap();
    let list = [Migration {
        gated: true,
        ..row("a", first)
    }];
    let next = Gates {
        next_major: true,
        ..OPEN
    };

    let off = migrate(dir.path(), &list, OPEN, &[]);
    let on = migrate(dir.path(), &list, next, &[]);

    assert_eq!(off, (0, "nothing to migrate\n".to_owned()));
    assert_eq!(on, (0, "applied a: rewrite settings\n".to_owned()));
}

#[test]
fn an_agent_may_not_apply() {
    let dir = tempfile::tempdir().unwrap();
    let under_agent = Gates {
        under_agent: true,
        ..OPEN
    };

    let (code, _) = migrate(dir.path(), &[row("a", first)], under_agent, &[]);

    assert_eq!((code, read(dir.path(), "log")), (1, None));
}

fn rewrite_shared(paths: &Paths) -> Result<Vec<Change>, MigrateError> {
    Ok(vec![Change::Write {
        path: paths.root.join("shared"),
        contents: "new".to_owned(),
    }])
}

#[test]
fn a_rewritten_file_keeps_its_mode() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("shared");

    fs::write(&shared, "old").unwrap();
    fs::set_permissions(&shared, Permissions::from_mode(0o666)).unwrap();
    migrate(dir.path(), &[row("a", rewrite_shared)], OPEN, &[]);

    assert_eq!(
        fs::metadata(&shared).unwrap().permissions().mode() & 0o777,
        0o666
    );
}

#[test]
fn the_unread_keys_are_listed_only_where_set() {
    let root = tempfile::tempdir().unwrap();
    let row = &ob_migrate::MIGRATIONS[0];
    let paths = Paths {
        root: root.path().to_path_buf(),
        home: root.path().to_path_buf(),
    };
    let step = |key: &str, file: &str| Change::Manual {
        step: format!("remove `{key}` from {file}"),
    };

    assert!(row.gated);
    assert_eq!((row.plan)(&paths).unwrap(), []);
    fs::write(
        root.path().join("config.yml"),
        "logs: {}\ntimeouts: {gh-seconds: 5, git-seconds: 5}\nrepos: {web: {browser: {mode: auto}}}\n",
    )
    .unwrap();
    fs::create_dir_all(root.path().join("ws/web")).unwrap();
    fs::write(
        root.path().join("ws/web/overbridge.yml"),
        "browser: {idle-close-minutes: 5}\n",
    )
    .unwrap();
    assert_eq!(
        (row.plan)(&paths).unwrap(),
        [
            step("logs", "config.yml"),
            step("timeouts.gh-seconds", "config.yml"),
            step("browser.mode: auto", "config.yml"),
            step("browser.idle-close-minutes", "ws/web/overbridge.yml")
        ]
    );
    fs::write(root.path().join("config.yml"), "logs: [\n").unwrap();
    assert!(matches!((row.plan)(&paths), Err(MigrateError::Plan(_))));
}

/// The automatic run's answer: what it said, and whether it asked who runs it.
fn automatic(root: &Path, list: &[Migration], under_agent: bool) -> (String, bool) {
    let said = RefCell::new(String::new());
    let asked = Cell::new(false);
    let line = |text: &str| said.borrow_mut().extend([text, "\n"]);
    let paths = Paths {
        root: root.to_path_buf(),
        home: root.to_path_buf(),
    };
    let who = || {
        asked.set(true);
        under_agent
    };

    auto(
        &paths,
        list,
        false,
        who,
        &Io {
            out: &line,
            err: &line,
        },
    );

    (said.take(), asked.get())
}

#[test]
fn the_automatic_run_applies_once_then_says_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let list = [row("a", first)];

    let one = automatic(dir.path(), &list, false);
    let two = automatic(dir.path(), &list, false);

    assert_eq!(one, ("applied a: rewrite settings\n".to_owned(), true));
    assert_eq!(two, (String::new(), false));
    assert_eq!(read(dir.path(), "log").as_deref(), Some("1"));
}

#[test]
fn the_automatic_run_leaves_an_agent_nothing_to_apply() {
    let dir = tempfile::tempdir().unwrap();

    let seen = automatic(dir.path(), &[row("a", first)], true);

    assert_eq!(seen, (String::new(), true));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn an_automatic_failure_is_reported_and_retried() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("kept"), "old").unwrap();
    symlink("kept", dir.path().join("link")).unwrap();
    let list = [row("a", broken)];

    let (one, _) = automatic(dir.path(), &list, false);
    let (two, _) = automatic(dir.path(), &list, false);

    assert!(
        one.starts_with(
            "overbridge: automatic migration: migration a failed and changed nothing: "
        ),
        "{one}"
    );
    assert_eq!(two, one);
    assert_eq!(read(dir.path(), "kept").as_deref(), Some("old"));
}

#[test]
fn the_automatic_run_leaves_a_manual_step_for_migrate() {
    let dir = tempfile::tempdir().unwrap();
    let list = [row("a", by_hand), row("b", first)];

    let (said, _) = automatic(dir.path(), &list, false);

    assert_eq!(
        said,
        "overbridge: migration a has steps for you: run 'overbridge migrate'\n"
    );
    assert_eq!(read(dir.path(), ".overbridge/migrations.json"), None);
    assert_eq!(read(dir.path(), "log"), None);
}

#[test]
fn concurrent_starts_apply_a_migration_once() {
    let dir = tempfile::tempdir().unwrap();
    let start = Barrier::new(4);

    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                start.wait();
                automatic(dir.path(), &[row("a", first)], false)
            });
        }
    });

    assert_eq!(read(dir.path(), "log").as_deref(), Some("1"));
}
