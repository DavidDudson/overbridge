//! `ob-work` against the TypeScript CLI's output: the files in `tests/golden` are what `overbridge` prints over the
//! fixture root there (frozen; edit them by hand).

#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside a #[test] fn: a failure should abort the test with the error"
)]

use std::path::{Path, PathBuf};

use ob_cli::{Env, GitCli};
use ob_work::skill::{Host, begin, prereqs};
use ob_work::{Exit, Io, ROUTES, run};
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

/// A copy of the fixture root (outside any git checkout) and the process context over it.
struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    env: Env,
    host: Host,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();

    copy(&golden().join("root"), &root);
    let env = Env {
        cwd: root.join("w/app"),
        root: root.clone(),
        name: Some("w".to_owned()),
    };
    let host = Host {
        home: root.join("home"),
        claude_config_dir: Some(root.join("claude")),
    };

    World {
        _dir: dir,
        root,
        env,
        host,
    }
}

fn want(file: &str) -> String {
    std::fs::read_to_string(golden().join(file)).unwrap()
}

/// What a command printed, with the fixture root named `<ROOT>` and the time zeroed.
fn shown(world: &World, text: &str) -> String {
    let at = regex_free_zero_at(text);

    at.replace(world.root.to_str().unwrap(), "<ROOT>")
}

fn regex_free_zero_at(text: &str) -> String {
    let Some(at) = text.find("\"at\":") else {
        return text.to_owned();
    };
    let (head, rest) = text.split_at(at + 5);
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();

    format!("{head}0{}", rest.get(digits..).unwrap_or_default())
}

fn printed(world: &World, args: &[&str]) -> String {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = {
        let mut io = Io {
            now_ms: 1_797_425_304_901,
            out: &mut out,
            err: &mut err,
        };

        match args.as_slice() {
            [first] if first == "prereqs" => prereqs(&world.host, &mut io),
            [first, rest @ ..] if first == "skill" => {
                let rest: Vec<&str> = rest.iter().map(String::as_str).collect();

                begin(&world.env, &GitCli, &world.host, &rest, &mut io)
            }
            _ => run(&world.env, &args, &mut io),
        }
    };

    assert_eq!(exit, Exit::Code(0), "{args:?}");

    String::from_utf8(out).unwrap()
}

/// The commands the golden files cover, as the arguments and the file holding what TypeScript prints.
const CASES: &[(&[&str], &str)] = &[
    (&["whoami"], "whoami.txt"),
    (&["ahead"], "ahead.txt"),
    (&["ahead", "--json"], "ahead-json.txt"),
    (&["prereqs"], "prereqs.txt"),
    (&["app"], "app-list.txt"),
    (&["app", "web", "status"], "app-web.txt"),
    (&["app", "db"], "app-db.txt"),
    (&["app", "web", "log"], "app-log.txt"),
    (&["decorators", "ls"], "decorators-ls.txt"),
    (&["decorators", "refresh", "lint"], "decorators-refresh.txt"),
    (&["decorators", "refresh"], "decorators-refresh-all.txt"),
    (
        &[
            "skill",
            "begin",
            "loop-item",
            "--phase",
            "plan,read-item",
            "--config",
            "commands.test,loop.pr",
        ],
        "skill-begin.txt",
    ),
];

#[test]
fn commands_print_what_typescript_prints() {
    for (args, file) in CASES {
        let world = world();

        assert_eq!(
            shown(&world, &printed(&world, args)),
            want(file),
            "{args:?}"
        );
    }
}

#[test]
fn phase_writes_what_typescript_writes() {
    let world = world();

    assert_eq!(
        printed(&world, &["phase", "implement", "--stack", "2/3"]),
        ""
    );
    let file = std::fs::read_to_string(world.root.join(".overbridge/phase/w.json")).unwrap();

    assert_eq!(shown(&world, &file), want("phase-implement.txt"));
}

/// A source repo with one commit on `main`, for a clone.
fn source(dir: &Path) -> PathBuf {
    let src = dir.join("src");
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(&src)
            .status()
            .unwrap()
            .success();

        assert!(ok, "{args:?}");
    };

    std::fs::create_dir_all(&src).unwrap();
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "one"]);

    src
}

#[test]
fn init_and_repo_add_write_what_typescript_writes() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let root = base.join("root");
    let src = source(&base);
    let writer = World {
        _dir: dir,
        env: Env {
            cwd: base.clone(),
            root: root.clone(),
            name: None,
        },
        root,
        host: Host {
            home: base,
            claude_config_dir: None,
        },
    };
    let url = src.to_str().unwrap();
    let words = |args: &[&str]| -> (Exit, String, String) {
        let args: Vec<String> = args.iter().map(|left| (*left).to_owned()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &writer.env,
            &args,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );
        let show = |second: Vec<u8>| {
            String::from_utf8(second)
                .unwrap()
                .replace(writer.root.to_str().unwrap(), "<ROOT>")
                .replace(url, "<SRC>")
        };

        (exit, show(out), show(err))
    };

    assert_eq!(
        words(&["init"]),
        (Exit::Code(0), want("init.txt"), String::new())
    );
    assert_eq!(
        words(&["repo", "add", "alpha", url, "--branch", "main"]),
        (Exit::Code(0), String::new(), want("repo-add-alpha.txt"))
    );
    assert_eq!(
        words(&["repo", "add", "beta", url]),
        (Exit::Code(0), String::new(), want("repo-add-beta.txt"))
    );
    assert_eq!(
        shown(
            &writer,
            &std::fs::read_to_string(writer.root.join("repos.toml")).unwrap()
        )
        .replace(url, "<SRC>"),
        want("repos-after-add.toml")
    );
    for (args, said) in [
        (
            ["repo", "add", "beta", url].as_slice(),
            "overbridge: repo 'beta' already registered\n",
        ),
        (
            ["repo", "add", "bad name", url].as_slice(),
            "overbridge: invalid repo name 'bad name' (letters, digits, - and _)\n",
        ),
        (
            ["repo", "add", "only-name"].as_slice(),
            "overbridge: usage: overbridge repo add <name> <url> [--branch b]\n",
        ),
        (
            ["repo", "add", "x", url, "--branch"].as_slice(),
            "overbridge: Option '--branch <value>' argument missing\n",
        ),
    ] {
        assert_eq!(
            words(args),
            (Exit::Code(1), String::new(), said.to_owned()),
            "{args:?}"
        );
    }
    assert_eq!(
        words(&["init", "extra"]),
        (Exit::Code(0), want("init.txt"), String::new())
    );
}

#[test]
fn decorators_refresh_writes_what_typescript_writes() {
    let fixture = world();

    printed(&fixture, &["decorators", "refresh", "lint"]);
    let file = std::fs::read_to_string(
        fixture
            .root
            .join(".overbridge/decorators/lint.refresh.json"),
    )
    .unwrap();

    assert_eq!(shown(&fixture, &file), want("decorators-refresh-file.txt"));
}

#[test]
fn diff_focus_writes_what_typescript_writes() {
    let fixture = world();

    for path in ["/a/one.rs", "/a/two.rs", "/a/one.rs"] {
        assert_eq!(printed(&fixture, &["diff", "focus", path]), "");
    }
    let file = std::fs::read_to_string(fixture.root.join(".overbridge/diff-focus/w.json")).unwrap();

    assert_eq!(file, want("diff-focus-file.txt"));
}

/// What the server answers a `gh` read: the reply file both sides replay.
struct Replay(String);

impl ob_work::Server for Replay {
    fn post(&self, _path: &str, _body: &str) -> Option<(u16, String)> {
        Some((200, self.0.clone()))
    }
}

#[test]
fn gh_prints_what_typescript_prints() {
    let reply = want("gh-reply.json");

    for (args, file) in [
        (
            ["issues", "12", "13", "--repo", "acme/app"].as_slice(),
            "gh-issues.txt",
        ),
        (
            ["issues", "12", "13", "--repo", "acme/app", "--json"].as_slice(),
            "gh-issues-json.txt",
        ),
    ] {
        let ws = world();
        let words: Vec<String> = std::iter::once("gh")
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = ob_work::run_with(
            &ws.env,
            &words,
            &Replay(reply.clone()),
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        assert_eq!(exit, Exit::Code(0), "{args:?}");
        assert_eq!(String::from_utf8(out).unwrap(), want(file), "{args:?}");
        assert!(err.is_empty(), "{args:?}");
    }
}

fn git_in(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@x")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@x")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn commit_file(dir: &Path, file: &str) {
    std::fs::write(dir.join(file), file).unwrap();
    git_in(dir, &["add", "-A"]);
    git_in(dir, &["commit", "-q", "-m", file]);
}

/// The stack `l1 <- l2 <- top` in `w/app` as the TypeScript run was recorded: `l1` equals origin, origin's `l2` is one
/// commit ahead, and `top` (checked out) is unpushed.
fn stack_world() -> World {
    let ws_w = world();
    let (origin, work, other) = (
        ws_w.root.join("origin.git"),
        ws_w.root.join("w/app"),
        ws_w.root.join("other"),
    );
    let state = |pred: &Path| pred.to_str().unwrap().to_owned();

    git_in(
        &ws_w.root,
        &["init", "-q", "--bare", "-b", "main", &state(&origin)],
    );
    git_in(
        &ws_w.root,
        &["clone", "-q", &state(&origin), &state(&other)],
    );
    git_in(&other, &["checkout", "-q", "-b", "main"]);
    commit_file(&other, "a.txt");
    git_in(&other, &["push", "-q", "origin", "main"]);
    git_in(
        &ws_w.root,
        &[
            "clone",
            "-q",
            &state(&origin),
            &state(&ws_w.root.join("w/app.new")),
        ],
    );
    std::fs::remove_dir_all(&work).unwrap();
    std::fs::rename(ws_w.root.join("w/app.new"), &work).unwrap();
    for (branch, file) in [("l1", "l1.txt"), ("l2", "l2.txt")] {
        git_in(&work, &["checkout", "-q", "-b", branch]);
        commit_file(&work, file);
        git_in(&work, &["push", "-q", "origin", branch]);
    }
    git_in(&other, &["fetch", "-q"]);
    git_in(&other, &["checkout", "-q", "-b", "l2", "origin/l2"]);
    commit_file(&other, "x.txt");
    git_in(&other, &["push", "-q", "origin", "l2"]);
    git_in(&work, &["checkout", "-q", "-b", "top"]);
    commit_file(&work, "top.txt");
    std::fs::create_dir_all(ws_w.root.join(".bare/app.git")).unwrap();
    std::fs::write(
        ws_w.root.join(".bare/app.git/gh-stack"),
        r#"{"stacks":[{"number":1,"trunk":{"branch":"main"},"branches":[{"branch":"l1"},{"branch":"l2"},{"branch":"top"}]}]}"#,
    )
    .unwrap();

    ws_w
}

#[test]
fn stack_verify_prints_what_typescript_prints() {
    let ws_w = stack_world();

    for (args, code, file) in [
        (["stack", "verify"].as_slice(), 1, "stack-verify-dry.txt"),
        (
            ["stack", "verify", "--fix"].as_slice(),
            0,
            "stack-verify-fix.txt",
        ),
    ] {
        let words: Vec<String> = args.iter().map(|arg_a| (*arg_a).to_owned()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &ws_w.env,
            &words,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        assert_eq!(exit, Exit::Code(code), "{args:?}");
        assert_eq!(String::from_utf8(out).unwrap(), want(file), "{args:?}");
        assert!(err.is_empty(), "{args:?}");
    }
}

#[test]
fn skills_lint_prints_what_typescript_printed() {
    let cwd = golden().join("skills");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = ob_work::skills_lint(&cwd, &["lint", "plugin"], &mut out, &mut err);

    assert_eq!(code, 1);
    assert_eq!(String::from_utf8(out).unwrap(), want("skills-lint.txt"));
    assert_eq!(err, Vec::<u8>::new());
}

/// A route added without a golden case would answer natively unchecked against TypeScript.
#[test]
fn every_route_has_a_golden_case() {
    let cased: Vec<&str> = CASES
        .iter()
        .filter_map(|(args, _)| args.first().copied())
        .chain([
            "phase",
            "gh",
            "stack",
            "verify",
            "silence",
            "init",
            "repo",
            "add",
            "diff",
            "focus",
            "widths",
            "scratch-tree",
            "pr",
            "checks",
            // `prs act` is replayed from tests/prs-act/cases.json by the unit test in src/pr_act.rs
            "prs",
            "act",
        ])
        .collect();
    let missing: Vec<&&[&str]> = ROUTES
        .iter()
        .filter(|words| !words.iter().all(|world| cased.contains(world)))
        .collect();

    assert_eq!(missing, Vec::<&&[&str]>::new());
}

/// A copy of the silence fixture root and the context over it.
fn silence_world() -> (tempfile::TempDir, Env) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();

    copy(&golden().join("silence-root"), &root);
    let env = Env {
        cwd: root.clone(),
        root,
        name: None,
    };

    (dir, env)
}

/// Run `silence <args>` at a fixed clock: the exit, stdout and stderr.
fn silence(env: &Env, server: &dyn ob_work::Server, args: &[&str]) -> (Exit, String, String) {
    let words: Vec<String> = std::iter::once("silence")
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = ob_work::run_with(
        env,
        &words,
        server,
        &mut Io {
            now_ms: 1_797_425_304_901,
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

#[test]
fn silence_prints_what_typescript_prints() {
    let (_dir, env) = silence_world();

    assert_eq!(
        silence(&env, &ob_work::NoServer, &["ls"]),
        (Exit::Code(0), want("silence-ls.txt"), String::new())
    );
    assert_eq!(
        silence(&env, &ob_work::NoServer, &["bogus"]),
        (Exit::Code(1), String::new(), want("silence-usage.txt"))
    );
}

#[test]
fn silence_toggle_writes_what_typescript_writes() {
    let (_dir, env) = silence_world();
    let url = |num: u32| format!("https://github.com/acme/app/pull/{num}");

    // the second toggle is an item already in the file: it keeps its place, as a JavaScript Map does
    assert_eq!(
        silence(&env, &ob_work::NoServer, &["toggle", &url(3)]),
        (Exit::Code(0), String::new(), want("silence-toggle.txt"))
    );
    assert_eq!(
        silence(&env, &ob_work::NoServer, &["toggle", &url(1)]).2,
        format!("unsilenced {}\n", url(1))
    );
    let saved = std::fs::read_to_string(env.root.join(".overbridge/silenced.json")).unwrap();
    // the golden has two different times; the fixed clock gives both the same
    let want_saved = want("silence-store.json")
        .replace("@AT1@", "2026-12-16T12:48:24.901Z")
        .replace("@AT2@", "2026-12-16T12:48:24.901Z");

    assert_eq!(saved, want_saved);
}

#[test]
fn silence_toggle_never_replaces_a_store_it_cannot_read() {
    for body in ["{ half", "[]", "{\"item\":{}}"] {
        let (_dir, env) = silence_world();
        let path = env.root.join(".overbridge/silenced.json");

        std::fs::write(&path, body).unwrap();
        let (exit, _, err) = silence(
            &env,
            &ob_work::NoServer,
            &["toggle", "https://github.com/acme/app/pull/3"],
        );

        assert_eq!(exit, Exit::Code(1), "{body}");
        assert!(
            err.contains("could not save the silence for"),
            "{body}: {err}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), body);
    }
}

/// A server whose scan answers with the mentions it was given, and records what it was asked.
struct Scan(std::sync::Mutex<Vec<String>>);

impl ob_work::Server for Scan {
    fn post(&self, path: &str, body: &str) -> Option<(u16, String)> {
        assert_eq!(path, "/refresh/silence");
        self.0.lock().unwrap().push(body.to_owned());

        Some((
            200,
            r#"{"mentions":{"https://github.com/acme/app/pull/1":"2026-12-07T00:00:00.000Z"}}"#
                .to_owned(),
        ))
    }
}

#[test]
fn silence_refresh_scans_the_watched_urls_and_keeps_the_newest_mention() {
    let (_dir, env) = silence_world();
    let server = Scan(std::sync::Mutex::new(Vec::new()));

    assert_eq!(
        silence(&env, &server, &["refresh"]),
        (
            Exit::Code(0),
            String::new(),
            "silence: 2 mentioned item(s)\n".to_owned()
        )
    );
    // the silenced and team items on GitHub, sorted: pull/4 was unsilenced by the user, and pull/gone is no issue or PR page
    assert_eq!(
        server.0.lock().unwrap().as_slice(),
        [
            r#"{"urls":["https://github.com/acme/app/issues/7","https://github.com/acme/app/pull/1","https://github.com/acme/app/pull/3"],"force":false}"#
        ]
    );
    let saved = std::fs::read_to_string(env.root.join(".overbridge/mentions.json")).unwrap();
    let signature = "https://github.com/acme/app/issues/7 2026-12-03T00:00:00.000Z\\nhttps://github.com/acme/app/pull/1 2026-12-01T00:00:00.000Z\\nhttps://github.com/acme/app/pull/3 2026-12-02T00:00:00.000Z";

    assert_eq!(
        saved,
        format!(
            "{{\n  \"at\": 1797425304901,\n  \"mentions\": {{\n    \"https://github.com/acme/app/issues/7\": \"2026-12-06T00:00:00.000Z\",\n    \"https://github.com/acme/app/pull/1\": \"2026-12-07T00:00:00.000Z\"\n  }},\n  \"signature\": \"{signature}\"\n}}\n"
        )
    );
}

/// A server that fails every scan the way the route does, and counts them.
struct Failing(std::sync::atomic::AtomicUsize);

impl ob_work::Server for Failing {
    fn post(&self, _path: &str, _body: &str) -> Option<(u16, String)> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);

        Some((
            502,
            r#"{"error":"GitHub rate limit","scanned":false}"#.to_owned(),
        ))
    }
}

#[test]
fn silence_refresh_keeps_the_last_mentions_when_a_scan_fails_and_skips_a_young_one() {
    let (_dir, env) = silence_world();
    let failing = Failing(std::sync::atomic::AtomicUsize::new(0));
    let mentions = env.root.join(".overbridge/mentions.json");

    assert_eq!(
        silence(&env, &failing, &["refresh"]),
        (
            Exit::Code(0),
            String::new(),
            "silence: 1 mentioned item(s); GitHub rate limit\n".to_owned()
        )
    );
    // the old mention stays, and the failure is recorded with no signature, so the next refresh scans again
    assert_eq!(
        std::fs::read_to_string(&mentions).unwrap(),
        "{\n  \"at\": 1797425304901,\n  \"mentions\": {\n    \"https://github.com/acme/app/issues/7\": \"2026-12-06T00:00:00.000Z\"\n  },\n  \"error\": \"GitHub rate limit\"\n}\n"
    );
    silence(&env, &failing, &["refresh"]);
    assert_eq!(failing.0.load(std::sync::atomic::Ordering::SeqCst), 2);

    // a good scan of the same set is skipped while it is young: the server is not asked again
    let good = Scan(std::sync::Mutex::new(Vec::new()));

    silence(&env, &good, &["refresh"]);
    silence(&env, &good, &["refresh"]);
    assert_eq!(good.0.lock().unwrap().len(), 1);
}
