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
fn shown(w: &World, text: &str) -> String {
    let at = regex_free_zero_at(text);

    at.replace(w.root.to_str().unwrap(), "<ROOT>")
}

fn regex_free_zero_at(text: &str) -> String {
    let Some(i) = text.find("\"at\":") else {
        return text.to_owned();
    };
    let (head, rest) = text.split_at(i + 5);
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();

    format!("{head}0{}", rest.get(digits..).unwrap_or_default())
}

fn printed(w: &World, args: &[&str]) -> String {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = {
        let mut io = Io {
            now_ms: 1_797_425_304_901,
            out: &mut out,
            err: &mut err,
        };

        match args.as_slice() {
            [p] if p == "prereqs" => prereqs(&w.host, &mut io),
            [s, rest @ ..] if s == "skill" => {
                let rest: Vec<&str> = rest.iter().map(String::as_str).collect();

                begin(&w.env, &GitCli, &w.host, &rest, &mut io)
            }
            _ => run(&w.env, &args, &mut io),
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
        let w = world();

        assert_eq!(shown(&w, &printed(&w, args)), want(file), "{args:?}");
    }
}

#[test]
fn phase_writes_what_typescript_writes() {
    let w = world();

    assert_eq!(printed(&w, &["phase", "implement", "--stack", "2/3"]), "");
    let file = std::fs::read_to_string(w.root.join(".overbridge/phase/w.json")).unwrap();

    assert_eq!(shown(&w, &file), want("phase-implement.txt"));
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
        let w = world();
        let words: Vec<String> = std::iter::once("gh")
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = ob_work::run_with(
            &w.env,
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
    let w = world();
    let (origin, work, other) = (
        w.root.join("origin.git"),
        w.root.join("w/app"),
        w.root.join("other"),
    );
    let s = |p: &Path| p.to_str().unwrap().to_owned();

    git_in(
        &w.root,
        &["init", "-q", "--bare", "-b", "main", &s(&origin)],
    );
    git_in(&w.root, &["clone", "-q", &s(&origin), &s(&other)]);
    git_in(&other, &["checkout", "-q", "-b", "main"]);
    commit_file(&other, "a.txt");
    git_in(&other, &["push", "-q", "origin", "main"]);
    git_in(
        &w.root,
        &["clone", "-q", &s(&origin), &s(&w.root.join("w/app.new"))],
    );
    std::fs::remove_dir_all(&work).unwrap();
    std::fs::rename(w.root.join("w/app.new"), &work).unwrap();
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
    std::fs::create_dir_all(w.root.join(".bare/app.git")).unwrap();
    std::fs::write(
        w.root.join(".bare/app.git/gh-stack"),
        r#"{"stacks":[{"number":1,"trunk":{"branch":"main"},"branches":[{"branch":"l1"},{"branch":"l2"},{"branch":"top"}]}]}"#,
    )
    .unwrap();

    w
}

#[test]
fn stack_verify_prints_what_typescript_prints() {
    let w = stack_world();

    for (args, code, file) in [
        (["stack", "verify"].as_slice(), 1, "stack-verify-dry.txt"),
        (
            ["stack", "verify", "--fix"].as_slice(),
            0,
            "stack-verify-fix.txt",
        ),
    ] {
        let words: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &w.env,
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

/// A route added without a golden case would answer natively unchecked against TypeScript.
#[test]
fn every_route_has_a_golden_case() {
    let cased: Vec<&str> = CASES
        .iter()
        .filter_map(|(args, _)| args.first().copied())
        .chain(["phase", "gh", "stack", "verify"])
        .collect();
    let missing: Vec<&&[&str]> = ROUTES
        .iter()
        .filter(|words| !words.iter().all(|w| cased.contains(w)))
        .collect();

    assert_eq!(missing, Vec::<&&[&str]>::new());
}
