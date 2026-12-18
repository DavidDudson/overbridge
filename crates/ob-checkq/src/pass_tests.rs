use crate::config::Cache;
use crate::pass::{self, *};

const KEPT_PASSES: usize = 500;
const FAILURE_MAX_AGE_MS: f64 = 600_000.0;
const TEST_FAILURE_MAX_AGE_MS: f64 = 120_000.0;

fn entry<'a>(repo: &'a str, command: &'a str, dir: &'a str) -> Entry<'a> {
    Entry { repo, command, dir }
}

fn with_success(store: Passes, repo: &str, command: &str, one: Pass, dir: &str) -> Passes {
    pass::with_success(store, entry(repo, command, dir), one, &Cache::default())
}

fn with_failure(
    store: FailureStore,
    repo: &str,
    command: &str,
    one: Option<Failure>,
    dir: &str,
) -> FailureStore {
    pass::with_failure(store, entry(repo, command, dir), one, &Cache::default())
}

fn record_success(meta: &Path, repo: &str, command: &str, one: Pass, dir: &str) {
    pass::record_success(meta, entry(repo, command, dir), one, &Cache::default());
}

fn record_failure(meta: &Path, repo: &str, command: &str, one: Option<Failure>, dir: &str) {
    pass::record_failure(meta, entry(repo, command, dir), one, &Cache::default());
}

fn failed_on<'a>(
    store: &'a FailureStore,
    repo: &str,
    command: &str,
    stamp: &Pass,
    dir: &str,
) -> Option<&'a Failure> {
    pass::failed_on(store, entry(repo, command, dir), stamp, &Cache::default())
}

fn network_failure(tail: &str) -> bool {
    pass::network_failure(tail, &Cache::default())
}
use pretty_assertions::assert_eq;
use rstest::rstest;
use std::collections::BTreeMap;
use std::path::Path;

type StampCase<'a> = (&'a [&'a str], &'a [(&'a str, &'a str)], &'a str, &'a str);
type RefCase<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)], Option<&'a str>);

struct Gone;

impl InputsDeps for Gone {
    fn list(&self) -> Vec<String> {
        strings(&["a.txt"])
    }

    fn read(&self, _: &str) -> Option<Vec<u8>> {
        None
    }
}

struct Files(BTreeMap<String, Vec<u8>>);

impl Files {
    fn of(entries: &[(&str, &str)]) -> Self {
        Self(
            entries
                .iter()
                .map(|(pred, ch)| ((*pred).to_owned(), ch.as_bytes().to_vec()))
                .collect(),
        )
    }
}

impl InputsDeps for Files {
    fn list(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.0.get(path).cloned()
    }
}

fn strings(left: &[&str]) -> Vec<String> {
    left.iter().map(|string| (*string).to_owned()).collect()
}

fn stamp(globs: &[&str], files: &[(&str, &str)], salt: &str) -> Option<String> {
    inputs_stamp(&strings(globs), &Files::of(files), salt)
}

const STAMPED: f64 = 1_700_000_000_000.0;

fn pass_at(tree: &str, at_ms: f64) -> Pass {
    Pass {
        tree: tree.to_owned(),
        at_ms,
    }
}

fn failure(tree: &str, exit: i64) -> Failure {
    Failure {
        tree: tree.to_owned(),
        at_ms: STAMPED,
        exit,
        tail: "boom".to_owned(),
    }
}

/// Recorded from `passKey` in `src/check-pass.ts`.
#[test]
fn pass_key_is_the_ts_digest() {
    let cases: &[(&str, &str, &str, &str)] = &[
        (
            "app",
            "",
            "just test",
            "b66df712699376c68abb62bf8ffc2ac86fe98e3f52c8b29f88ece9fb303fc784",
        ),
        (
            "app",
            "packages/a",
            "vitest run ./unit.test.ts",
            "fe9e71fc12fedee407580d586d853b1434d4433d425a75f41c7f8ca6cf932208",
        ),
        (
            "r\"x",
            "d\\ir",
            "echo 'é' \n tab\t 😀 \u{1}",
            "7c557d15e8f3afac9eccf02da462278d3c96a136e1071f267313c8cc1da47c30",
        ),
        (
            "",
            "",
            "",
            "799c55d702efedb7750db18b36386fc3a3f4be7dddcfb649adeb41a3ed0da228",
        ),
    ];

    for (repo, dir, command, key) in cases {
        assert_eq!(
            entry_key(repo, dir, command),
            *key,
            "{repo} {dir} {command}"
        );
    }
}

/// Recorded from `inputsStamp` in `src/check-pass.ts` (`**` also covers a dotdir, a non-BMP and a BMP-top path: UTF-16 order).
#[test]
fn inputs_stamp_is_the_ts_digest() {
    let cases: &[StampCase<'_>] = &[
        (
            &["package.json", "src/**"],
            &[("package.json", "1"), ("src/a.ts", "a"), ("README.md", "x")],
            "",
            "inputs:0503d60acb9dd1ffc89d0a79f17b48f6123141e692b7b03deff5619ab6de9ca4",
        ),
        (
            &["./package.json"],
            &[("package.json", "1")],
            "/ws/one",
            "inputs:53e986eae1048028efd8206200b7557a70b9d9f5ea354e8aec2161172b0dfebc",
        ),
        (
            &["**"],
            &[
                (".github/x", "1"),
                ("é.txt", "é"),
                ("z.txt", "z"),
                ("𐀀.txt", "astral"),
                ("￿.txt", "bmp"),
            ],
            "/ws/two",
            "inputs:7d6683d605cbc5e06e0d90fa52a8f466efe8c282a1e67ef82da3a30684feba70",
        ),
        (
            &["*.txt", "src/**/*.ts"],
            &[
                ("a.txt", "1"),
                ("src/x/b.ts", "2"),
                ("src/c.ts", "3"),
                ("d/e.txt", "4"),
            ],
            "",
            "inputs:bbad8f0a50a1ad422012b8442e4a43e299fcf5532349bfe693ff9dd6da57386d",
        ),
    ];

    for (globs, files, salt, expected) in cases {
        assert_eq!(
            stamp(globs, files, salt).as_deref(),
            Some(*expected),
            "{globs:?}"
        );
    }
}

#[test]
fn inputs_stamp_ignores_what_no_glob_matches_and_follows_what_one_does() {
    let globs = ["src/**"];
    let base = stamp(&globs, &[("src/a.ts", "a")], "");

    assert_eq!(
        stamp(
            &globs,
            &[("src/a.ts", "a"), ("README.md", "x"), ("new.txt", "n")],
            ""
        ),
        base
    );
    assert_ne!(stamp(&globs, &[("src/a.ts", "b")], ""), base);
    assert_ne!(
        stamp(&globs, &[("src/a.ts", "a"), ("src/b.ts", "")], ""),
        base
    );
    assert_ne!(stamp(&globs, &[("src/a.ts", "a")], "/ws/one"), base);
    assert_ne!(stamp(&["src/*"], &[("src/a.ts", "a")], ""), base);
    assert_eq!(
        stamp(&["./src/**"], &[("src/a.ts", "a")], "").is_some(),
        true
    );
}

#[test]
fn inputs_stamp_is_none_without_a_readable_match() {
    assert_eq!(stamp(&["nothing/**"], &[("a.txt", "1")], ""), None);

    assert_eq!(inputs_stamp(&strings(&["a.txt"]), &Gone, ""), None);
}

#[test]
fn an_unreadable_input_is_skipped() {
    struct HalfGone;
    impl InputsDeps for HalfGone {
        fn list(&self) -> Vec<String> {
            strings(&["src/a.ts", "src/b.ts"])
        }
        fn read(&self, pred: &str) -> Option<Vec<u8>> {
            (pred == "src/a.ts").then(|| b"a".to_vec())
        }
    }

    assert_eq!(
        inputs_stamp(&strings(&["src/**"]), &HalfGone, ""),
        stamp(&["src/**"], &[("src/a.ts", "a")], "")
    );
}

struct FakeGit {
    listing: Option<&'static str>,
}

impl Worktree for FakeGit {
    fn ls_files(&self, dir: &str) -> Option<String> {
        assert_eq!(dir, "/ws/app");
        self.listing.map(str::to_owned)
    }

    fn read(&self, dir: &str, path: &str) -> Option<Vec<u8>> {
        assert_eq!(dir, "/ws/app");
        (path != "gone.ts").then(|| path.as_bytes().to_vec())
    }
}

#[test]
fn worktree_stamp_dedupes_the_listing_and_salts_with_the_dir() {
    let git = FakeGit {
        listing: Some("src/a.ts\0src/a.ts\0\0src/b.ts\0gone.ts\0"),
    };
    let globs = strings(&["**"]);
    let expected = inputs_stamp(
        &globs,
        &Files::of(&[("src/a.ts", "src/a.ts"), ("src/b.ts", "src/b.ts")]),
        "/ws/app",
    );

    assert_eq!(worktree_inputs_stamp("/ws/app", &globs, &git), expected);
    assert!(expected.is_some());
    assert_eq!(
        worktree_inputs_stamp("/ws/app", &globs, &FakeGit { listing: None }),
        None
    );
}

/// Recorded from `new Bun.Glob(glob).match(path)`.
#[test]
fn glob_matches_bun() {
    let cases: &[(&str, &str, bool)] = &[
        ("*", "a", true),
        ("*", ".a", true),
        ("*", "a/b", false),
        ("**", "a/b", true),
        ("**", ".a/b", true),
        ("**/*.ts", "a.ts", true),
        ("**/*.ts", "x/y/a.ts", true),
        ("**/*.ts", "x/.y/a.ts", true),
        ("src/**", "src/a", true),
        ("src/**", "src/a/b", true),
        ("src/**", "src", false),
        ("src/**/", "src/a", false),
        ("src/**/b", "src/b", true),
        ("src/**/b", "src/a/b", true),
        ("src/**/b", "src/a/c/b", true),
        ("a?c", "abc", true),
        ("a?c", "a/c", false),
        ("a?c", "a.c", true),
        ("?", "é", true),
        ("?", "😀", true),
        ("*", "😀", true),
        ("[abc]", "b", true),
        ("[a-c]x", "bx", true),
        ("[!a]", "b", true),
        ("[!a]", "a", false),
        ("[^a]", "b", true),
        ("[^a]", "a", false),
        ("[a", "[a", false),
        ("a]", "a]", true),
        ("{a,b}", "a", true),
        ("{a,b}", "c", false),
        ("{a,b/c}", "b/c", true),
        ("{a,{b,c}}", "c", true),
        ("{a}", "a", true),
        ("{a}", "{a}", false),
        ("{}", "{}", false),
        ("a{,b}", "a", true),
        ("a{,b}", "ab", true),
        ("{a,b", "{a,b", false),
        ("a,b", "a,b", true),
        ("\\*", "*", true),
        ("\\*", "a", false),
        ("\\a", "a", true),
        ("\\\\", "\\", true),
        ("!a", "b", true),
        ("!a", "a", false),
        ("!!a", "a", true),
        ("a!", "a!", true),
        ("a*b", "a/b", false),
        ("a*b", "axb", true),
        ("a*b", "ab", true),
        ("*.txt", "a.txt", true),
        ("*.txt", ".txt", true),
        ("**/a", "a", true),
        ("**/a", "x/a", true),
        ("a/**", "a", false),
        ("a/**", "a/", true),
        ("a/**/", "a/b/", true),
        ("**/**", "a", true),
        ("a**b", "axb", true),
        ("a**b", "a/b", false),
        ("a**b", "ax/yb", false),
        ("**a", "x/a", false),
        ("**a", "xa", true),
        ("a/*", "a/b", true),
        ("a/*", "a/b/c", false),
        ("./a", "a", false),
        ("a//b", "a/b", false),
        ("[a-z]*", "abc", true),
        ("[]a]", "a", true),
        ("[]a]", "]", true),
        ("[a-]", "-", true),
        ("[[:alpha:]]", "a", false),
        ("*(a|b)", "a", false),
        ("+(a)", "a", false),
        ("@(a)", "a", false),
        ("a.b", "a.b", true),
        ("a.b", "axb", false),
        ("(a)", "(a)", true),
        ("a+", "a+", true),
        ("a+", "aa", false),
        ("a|b", "a", false),
        ("a|b", "a|b", true),
        ("$a", "$a", true),
        ("^a", "^a", true),
        ("[\\]]", "]", true),
        ("{a,b}c", "bc", true),
        ("*{a,b}", "xb", true),
        ("**/{a,b}", "x/b", true),
        ("{**/a,b}", "x/a", true),
        ("[a-c", "a", false),
        ("*", "a\nb", true),
        ("a", "A", false),
        ("é", "é", true),
        ("[é-ü]", "ö", true),
        ("[😀]", "😀", true),
        ("package.json", "package.json", true),
        ("src/**/*.ts", "src/a.ts", true),
        ("src/**/*.ts", "src/x/a.ts", true),
        ("*.{ts,js}", "a.js", true),
        ("**/*", "a", true),
        ("**/*", "a/b", true),
    ];

    let wrong: Vec<String> = cases
        .iter()
        .filter(|(guard, pred, want)| glob::Glob::new(guard).is_match(pred) != *want)
        .map(|(guard, pred, want)| format!("{guard:?} {pred:?} want {want}"))
        .collect();

    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn a_pass_matches_only_the_same_repo_command_tree_and_dir() {
    let store = with_success(
        Passes::default(),
        "app",
        "just test",
        pass_at("t1", 1.0),
        "",
    );

    assert!(passed_on(&store, "app", "just test", "t1", ""));
    assert!(!passed_on(&store, "app", "just test", "t2", ""));
    assert!(!passed_on(&store, "app", "just lint", "t1", ""));
    assert!(!passed_on(&store, "other", "just test", "t1", ""));
    assert!(!passed_on(&store, "app", "just test", "t1", "packages/a"));

    let sub = with_success(
        Passes::default(),
        "app",
        "c",
        pass_at("t1", 1.0),
        "packages/a",
    );
    assert!(passed_on(&sub, "app", "c", "t1", "packages/a"));
    assert!(!passed_on(&sub, "app", "c", "t1", "packages/b"));
}

#[test]
fn a_later_pass_replaces_the_earlier_tree_and_moves_to_the_end() {
    let store = with_success(Passes::default(), "app", "c", pass_at("t1", 1.0), "");
    let store = with_success(store, "app", "other", pass_at("t", 2.0), "");
    let store = with_success(store, "app", "c", pass_at("t2", 3.0), "");

    assert!(!passed_on(&store, "app", "c", "t1", ""));
    assert!(passed_on(&store, "app", "c", "t2", ""));
    assert_eq!(
        store.keys().collect::<Vec<_>>(),
        [entry_key("app", "", "other"), entry_key("app", "", "c")]
    );
}

#[test]
fn only_the_newest_kept_passes_stay() {
    let store = (0..KEPT_PASSES + 5).fold(Passes::default(), |string, idx| {
        with_success(string, "app", &format!("c{idx}"), pass_at("t", 0.0), "")
    });

    assert_eq!(store.len(), KEPT_PASSES);
    assert!(!passed_on(&store, "app", "c0", "t", ""));
    assert!(passed_on(
        &store,
        "app",
        &format!("c{}", KEPT_PASSES + 4),
        "t",
        ""
    ));
}

#[rstest]
#[case::passed(0, Some("t1"), Some("t1"), true)]
#[case::failed(1, Some("t1"), Some("t1"), false)]
#[case::tree_moved(0, Some("t1"), Some("t2"), false)]
#[case::tree_lost(0, Some("t1"), None, false)]
#[case::never_stamped(0, None, None, false)]
fn a_pass_records_only_on_an_unchanged_tree(
    #[case] code: i64,
    #[case] before: Option<&str>,
    #[case] after: Option<&str>,
    #[case] expected: bool,
) {
    assert_eq!(should_record(code, before, after), expected);
}

/// Recorded from `JSON.stringify` of the TS stores: same keys, key order and number text.
#[test]
fn stores_serialize_to_the_ts_bytes() {
    let passes = with_success(
        with_success(Passes::default(), "app", "a", pass_at("t1", 1.5), ""),
        "app",
        "b",
        pass_at("t2", 2.0),
        "",
    );
    assert_eq!(
        json(&passes),
        "{\"361bc9d2b21d6e55efc988fb147a1846acc8a58ae423cc9058f52313d2640ec2\":{\"tree\":\"t1\",\"atMs\":1.5},\"fbcc689a42ca45f118cb07fb2c4bd90e8ba91da0d630a41c2379200986a93cd8\":{\"tree\":\"t2\",\"atMs\":2}}"
    );

    let tail = "boom \"q\" \u{1} é 😀 \u{2028} \u{7f}\n";
    let failures = with_failure(
        with_failure(
            FailureStore::default(),
            "app",
            "a",
            Some(Failure {
                tree: "t1".to_owned(),
                at_ms: 5.0,
                exit: 2,
                tail: tail.to_owned(),
            }),
            "",
        ),
        "app",
        "b",
        Some(Failure {
            tree: "t2".to_owned(),
            at_ms: 6.0,
            exit: 1,
            tail: String::new(),
        }),
        "sub",
    );
    assert_eq!(
        json(&failures),
        "{\"361bc9d2b21d6e55efc988fb147a1846acc8a58ae423cc9058f52313d2640ec2\":{\"tree\":\"t1\",\"atMs\":5,\"exit\":2,\"tail\":\"boom \\\"q\\\" \\u0001 é 😀 \u{2028} \u{7f}\\n\"},\"8d8dccfeb8303881609d1baa710a2ef9ffb7b7d24d94210a9c9d1dab65011cb0\":{\"tree\":\"t2\",\"atMs\":6,\"exit\":1,\"tail\":\"\"}}"
    );
}

#[test]
fn passes_round_trip_through_the_file_and_a_bad_file_reads_as_empty() {
    let meta = tempfile::tempdir().unwrap();
    assert_eq!(read_passes(meta.path()), Passes::default());

    record_success(meta.path(), "app", "just test", pass_at("t1", 5.0), "");
    record_success(meta.path(), "app", "just lint", pass_at("t2", 6.0), "sub");
    let text = std::fs::read_to_string(passes_file(meta.path())).unwrap();
    assert_eq!(
        text,
        format!(
            "{{\"{}\":{{\"tree\":\"t1\",\"atMs\":5}},\"{}\":{{\"tree\":\"t2\",\"atMs\":6}}}}\n",
            entry_key("app", "", "just test"),
            entry_key("app", "sub", "just lint")
        )
    );
    let read = read_passes(meta.path());
    assert!(passed_on(&read, "app", "just test", "t1", ""));
    assert!(passed_on(&read, "app", "just lint", "t2", "sub"));

    for bad in ["{not json", "[]", "\"x\"", "null", ""] {
        std::fs::write(passes_file(meta.path()), bad).unwrap();
        assert_eq!(read_passes(meta.path()), Passes::default(), "{bad}");
    }

    std::fs::write(
        passes_file(meta.path()),
        r#"{"k":{"tree":3,"atMs":1},"j":"x","m":{"tree":"t"},"ok":{"tree":"t","atMs":2},"a":[]}"#,
    )
    .unwrap();
    assert_eq!(read_passes(meta.path()).keys().collect::<Vec<_>>(), ["ok"]);
}

#[test]
fn a_file_keeps_its_key_order_when_read_and_rewritten() {
    let meta = tempfile::tempdir().unwrap();
    std::fs::write(
        passes_file(meta.path()),
        r#"{"zz":{"tree":"a","atMs":1},"aa":{"tree":"b","atMs":2}}"#,
    )
    .unwrap();
    record_success(meta.path(), "app", "c", pass_at("t", 3.0), "");
    let text = std::fs::read_to_string(passes_file(meta.path())).unwrap();

    assert!(
        text.starts_with(r#"{"zz":{"tree":"a","atMs":1},"aa":{"tree":"b","atMs":2},""#),
        "{text}"
    );
    assert_eq!(
        std::fs::read_dir(meta.path()).unwrap().count(),
        1,
        "no temp file is left behind"
    );
}

#[test]
fn a_failure_replays_only_on_the_stamp_it_failed_on() {
    let meta = tempfile::tempdir().unwrap();
    record_failure(
        meta.path(),
        "app",
        "vitest run a.ts",
        Some(failure("t1", 2)),
        "",
    );
    let store = read_failures(meta.path());
    let at = |ch: &str, tree: &str, dir: &str| {
        failed_on(&store, "app", ch, &pass_at(tree, STAMPED + 1.0), dir).cloned()
    };

    assert_eq!(at("vitest run a.ts", "t1", ""), Some(failure("t1", 2)));
    assert_eq!(at("vitest run a.ts", "t2", ""), None);
    assert_eq!(at("vitest run b.ts", "t1", ""), None);
    assert_eq!(at("vitest run a.ts", "t1", "sub"), None);
}

#[test]
fn a_failure_file_is_private_and_a_pass_or_new_failure_replaces_the_entry() {
    use std::os::unix::fs::PermissionsExt as _;

    let meta = tempfile::tempdir().unwrap();
    assert_eq!(read_failures(meta.path()), FailureStore::default());

    record_failure(meta.path(), "app", "x", Some(failure("t1", 1)), "");
    let mode = std::fs::metadata(failures_file(meta.path()))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);

    record_failure(meta.path(), "app", "x", Some(failure("t2", 2)), "");
    let store = read_failures(meta.path());
    assert_eq!(store.len(), 1);
    assert_eq!(
        failed_on(&store, "app", "x", &pass_at("t2", STAMPED), "").map(|func| func.exit),
        Some(2)
    );
    assert_eq!(
        failed_on(&store, "app", "x", &pass_at("t1", STAMPED), ""),
        None
    );

    record_failure(meta.path(), "app", "x", None, "");
    assert_eq!(read_failures(meta.path()), FailureStore::default());

    let before = std::fs::read(failures_file(meta.path())).unwrap();
    record_failure(meta.path(), "app", "never-failed", None, "");
    assert_eq!(std::fs::read(failures_file(meta.path())).unwrap(), before);
}

#[test]
fn a_corrupt_failure_file_reads_as_empty_and_bad_entries_are_dropped() {
    let meta = tempfile::tempdir().unwrap();

    for bad in [r#"{"k":{"tree":1},"j":["#, r#"{"k":{"tree":1}}"#] {
        std::fs::write(failures_file(meta.path()), bad).unwrap();
        assert_eq!(read_failures(meta.path()), FailureStore::default());
    }

    std::fs::write(
        failures_file(meta.path()),
        r#"{"a":{"tree":"t","atMs":1,"exit":1.5,"tail":""},"b":{"tree":"t","atMs":1,"exit":2,"tail":"x"},"c":{"tree":"t","atMs":1,"exit":2}}"#,
    )
    .unwrap();
    assert_eq!(read_failures(meta.path()).keys().collect::<Vec<_>>(), ["b"]);
}

#[rstest]
#[case::fresh(1_000.0 + FAILURE_MAX_AGE_MS - 1.0, "tsc --noEmit", true)]
#[case::expired(1_000.0 + FAILURE_MAX_AGE_MS, "tsc --noEmit", false)]
#[case::test_fresh(1_000.0 + TEST_FAILURE_MAX_AGE_MS - 1.0, "vitest run a.ts", true)]
#[case::test_expired(1_000.0 + TEST_FAILURE_MAX_AGE_MS, "vitest run a.ts", false)]
#[case::non_test_outlives_a_test(1_000.0 + TEST_FAILURE_MAX_AGE_MS, "tsc --noEmit", true)]
fn a_failure_replays_only_while_young(
    #[case] now: f64,
    #[case] command: &str,
    #[case] replayed: bool,
) {
    let aged = Failure {
        at_ms: 1_000.0,
        ..failure("t1", 1)
    };
    let store = with_failure(FailureStore::default(), "app", command, Some(aged), "");

    assert_eq!(
        failed_on(&store, "app", command, &pass_at("t1", now), "").is_some(),
        replayed
    );
}

#[test]
fn only_the_newest_kept_failures_stay() {
    let store = (0..KEPT_PASSES + 3).fold(FailureStore::default(), |string, idx| {
        with_failure(string, "app", &format!("c{idx}"), Some(failure("t", 1)), "")
    });

    assert_eq!(store.len(), KEPT_PASSES);
    assert_eq!(
        failed_on(&store, "app", "c0", &pass_at("t", STAMPED), ""),
        None
    );
    assert!(
        failed_on(
            &store,
            "app",
            &format!("c{}", KEPT_PASSES + 2),
            &pass_at("t", STAMPED),
            ""
        )
        .is_some()
    );
}

#[rstest]
#[case(0, false)]
#[case(1, true)]
#[case(2, true)]
#[case(3, false)]
#[case(75, false)]
#[case(124, false)]
#[case(126, false)]
#[case(127, false)]
#[case(137, false)]
#[case(143, false)]
fn exit_codes_that_say_something_about_the_inputs(#[case] code: i64, #[case] ok: bool) {
    assert_eq!(cacheable_exit(code), ok);
}

#[test]
fn a_failed_exit_is_replayed_only_when_cacheable_and_not_a_network_error() {
    let with_tail = |exit: i64, tail: &str| {
        let store = with_failure(
            FailureStore::default(),
            "app",
            "x",
            Some(Failure {
                tail: tail.to_owned(),
                ..failure("t1", exit)
            }),
            "",
        );
        failed_on(&store, "app", "x", &pass_at("t1", STAMPED), "").is_some()
    };

    assert!(with_tail(1, "boom"));
    assert!(!with_tail(1, "npm ERR! code ECONNRESET"));
    assert!(!with_tail(3, "boom"));
    assert!(!with_tail(124, "boom"));
}

/// Recorded from `networkFailure` in `src/check-pass.ts`.
#[test]
fn network_failure_matches_ts() {
    let cases: &[(&str, bool)] = &[
        (
            "FetchError: request to https://registry failed, reason: getaddrinfo ENOTFOUND registry",
            true,
        ),
        ("ERR_SOCKET_TIMEOUT while fetching", true),
        ("src/a.ts(3,1): error TS2304: Cannot find name 'x'.", false),
        ("npm ERR! code ECONNRESET", true),
        ("Connection Refused", true),
        ("connection timed out", true),
        ("could not resolve host: x", true),
        ("CONNECTION RESET by peer", true),
        ("TLS handshake timeout", true),
        ("ſocket hang up", false),
        ("socket hang up", true),
        ("network is unreachable", true),
        ("EAI_AGAIN", true),
        ("econnrefused", true),
        ("", false),
    ];

    for (tail, expected) in cases {
        assert_eq!(network_failure(tail), *expected, "{tail:?}");
    }
}

/// Recorded from `replayLine` in `src/check-pass.ts`.
#[test]
fn replay_line_is_the_ts_text() {
    let cases: &[(i64, f64, ReplayScope, &str)] = &[
        (
            2,
            180_000.0,
            ReplayScope::Inputs,
            "overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit 2 3 min ago on these exact inputs; ignored files and the environment are not compared: tsc --noEmit",
        ),
        (
            1,
            -5.0,
            ReplayScope::Tree,
            "overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit 1 0 min ago on this exact tree; ignored files and the environment are not compared: x",
        ),
        (
            1,
            30_000.0,
            ReplayScope::Tree,
            "overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit 1 1 min ago on this exact tree; ignored files and the environment are not compared: x",
        ),
        (
            1,
            90_000.0,
            ReplayScope::Tree,
            "overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit 1 2 min ago on this exact tree; ignored files and the environment are not compared: x",
        ),
        (
            1,
            29_999.0,
            ReplayScope::Tree,
            "overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit 1 0 min ago on this exact tree; ignored files and the environment are not compared: x",
        ),
    ];

    for (exit, age, scope, expected) in cases {
        let command = expected.rsplit(": ").next().unwrap();
        assert_eq!(replay_line(*exit, *age, *scope, command), *expected);
    }
}

/// Recorded from `checkKind` in `src/check-pass.ts`.
#[test]
fn check_kind_matches_ts() {
    let cases: &[(&str, &str)] = &[
        ("tsc --noEmit", "typecheck"),
        ("nx run web:typecheck", "typecheck"),
        ("oxlint src", "lint"),
        ("vitest run src/a.test.ts", "test"),
        ("bun test x", "test"),
        ("pnpm build", "build"),
        ("bun install", "other"),
        ("cargo check -p x", "typecheck"),
        ("cargo clippy", "lint"),
        ("cargo fmt --check", "lint"),
        ("TSC", "typecheck"),
        ("just lint-all", "lint"),
        ("contest", "other"),
        ("cargo test", "test"),
        ("latest", "other"),
        ("make bundle", "build"),
        ("spec_helper", "other"),
        ("specs", "other"),
        ("test-utils", "test"),
        ("retest", "other"),
        ("prettier --check .", "lint"),
        ("pytest -q", "test"),
        ("mypy .", "typecheck"),
        ("İtest", "test"),
        ("go vet ./..", "other"),
    ];

    for (command, kind) in cases {
        assert_eq!(check_kind(command), *kind, "{command}");
    }
}

#[rstest]
#[case(1, "vitest run a.ts", "test")]
#[case(1, "tsc", "typecheck")]
#[case(75, "vitest run a.ts", "queue")]
#[case(124, "vitest run a.ts", "timeout")]
#[case(127, "tsc", "typecheck")]
#[case(128, "vitest run a.ts", "killed")]
#[case(137, "vitest run a.ts", "killed")]
#[case(143, "tsc", "killed")]
fn failure_kind_prefers_what_stopped_the_run(
    #[case] code: i64,
    #[case] command: &str,
    #[case] kind: &str,
) {
    assert_eq!(failure_kind(code, command), kind);
}

#[test]
fn the_failure_marker_names_the_kind_and_a_replay() {
    assert_eq!(
        failure_marker("lint", false),
        "overbridge check failed [lint]"
    );
    assert_eq!(
        failure_marker("test", true),
        "overbridge check failed [test unchanged]"
    );
}

#[test]
fn the_tail_limits_are_the_ts_ones() {
    assert_eq!(KEPT_PASSES, 500);
    assert_eq!(
        (FAILURE_MAX_AGE_MS, TEST_FAILURE_MAX_AGE_MS),
        (600_000.0, 120_000.0)
    );
}

/// Recorded from `refsIn` in `src/check-pass.ts`.
#[test]
fn refs_in_matches_ts() {
    let cases: &[(&str, &[&str])] = &[
        ("vitest run --changed origin/main", &["origin/main"]),
        ("nx affected -t lint --base=origin/main", &["origin/main"]),
        ("nx affected -t lint --base main", &["main"]),
        ("vitest run --changed", &[]),
        ("vitest run --changed --reporter dot", &[]),
        ("just lint", &[]),
        ("vitest run --changed=origin/main", &["origin/main"]),
        ("vitest run --since origin/main", &["origin/main"]),
        ("nx affected --base='origin/main'", &["origin/main"]),
        (
            "nx affected --base=origin/main --since origin/main",
            &["origin/main"],
        ),
        ("  a   origin/x origin/a   ", &["origin/a", "origin/x"]),
        ("--base=", &[]),
        ("--base ", &[]),
        ("--base '\"main\"'", &["main"]),
        ("x origin/a;b origin/ok", &["origin/ok"]),
        ("origin/ \"origin/q\"", &["origin/", "origin/q"]),
        ("--changed=origin/b --base -x origin/b", &["origin/b"]),
        ("foo=origin/z --since=v1", &["origin/z", "v1"]),
        ("--changedx=origin/y", &["origin/y"]),
        ("é origin/é", &[]),
    ];

    for (command, expected) in cases {
        assert_eq!(refs_in(command), *expected, "{command:?}");
    }
}

#[rstest]
#[case("vitest run --changed origin/main", true)]
#[case("nx affected --base main", true)]
#[case("nx affected --related x", true)]
#[case("cmd --since=v1", true)]
#[case("cmd =origin", true)]
#[case("cmd --baseline", false)]
#[case("just lint", false)]
fn reads_a_ref_matches_the_ts_pattern(#[case] command: &str, #[case] expected: bool) {
    assert_eq!(reads_a_ref(command), expected);
}

/// Recorded from `refStamp` in `src/check-pass.ts`.
#[test]
fn ref_stamp_is_the_ts_digest() {
    let cases: &[RefCase<'_>] = &[
        (
            "t1",
            "vitest run --changed origin/main",
            &[("origin/main", "c1")],
            Some("t1+refs:3034c53202319cd40a21de3238c3185133ff314e8b3713837ee71aa68eea8d36"),
        ),
        (
            "t1",
            "nx affected --base=origin/main --since main",
            &[("origin/main", "c1"), ("main", "c2")],
            Some("t1+refs:877c29ecc276ed674cb91b4c718be15569e3d86943d5964c74552829b1f4c313"),
        ),
        ("t1", "vitest run --changed origin/gone", &[], None),
        ("t1", "just lint", &[], None),
    ];

    for (tree, command, refs, expected) in cases {
        let resolve = |res: &str| {
            refs.iter()
                .find(|(name, _)| *name == res)
                .map(|(_, val)| (*val).to_owned())
        };
        assert_eq!(
            ref_stamp(tree, command, &resolve).as_deref(),
            *expected,
            "{command}"
        );
    }
}

#[test]
fn a_moved_ref_or_tree_is_another_stamp() {
    let cmd = "vitest run --changed origin/main";
    let at = |sha: &'static str| move |_: &str| Some(sha.to_owned());

    assert_eq!(
        ref_stamp("t1", cmd, &at("c1")),
        ref_stamp("t1", cmd, &at("c1"))
    );
    assert_ne!(
        ref_stamp("t1", cmd, &at("c1")),
        ref_stamp("t1", cmd, &at("c2"))
    );
    assert_ne!(
        ref_stamp("t1", cmd, &at("c1")),
        ref_stamp("t2", cmd, &at("c1"))
    );
}

#[test]
fn a_configured_kept_passes_drops_the_oldest_entries() {
    let cache = Cache {
        kept_passes: 2,
        ..Cache::default()
    };
    let store = ["a", "b", "c"].iter().fold(Passes::default(), |acc, name| {
        pass::with_success(
            acc,
            entry("r", name, ""),
            Pass {
                tree: "t".to_owned(),
                at_ms: 1.0,
            },
            &cache,
        )
    });

    assert_eq!(store.len(), 2);
    assert_eq!(
        (
            passed_on(&store, "r", "a", "t", ""),
            passed_on(&store, "r", "c", "t", "")
        ),
        (false, true)
    );
}
