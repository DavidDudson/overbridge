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
    let w = World {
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
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &w.env,
            &args,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );
        let show = |b: Vec<u8>| {
            String::from_utf8(b)
                .unwrap()
                .replace(w.root.to_str().unwrap(), "<ROOT>")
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
            &w,
            &std::fs::read_to_string(w.root.join("repos.toml")).unwrap()
        )
        .replace(url, "<SRC>"),
        want("repos-after-add.toml")
    );
    // a taken or bad name, and a usage error, are TypeScript's to word
    for args in [
        ["repo", "add", "beta", url].as_slice(),
        ["repo", "add", "bad name", url].as_slice(),
        ["repo", "add", "only-name"].as_slice(),
        ["init", "extra"].as_slice(),
    ] {
        assert_eq!(
            words(args),
            (Exit::Fallback, String::new(), String::new()),
            "{args:?}"
        );
    }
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
        .chain(["phase", "gh", "init", "repo", "add"])
        .collect();
    let missing: Vec<&&[&str]> = ROUTES
        .iter()
        .filter(|words| !words.iter().all(|w| cased.contains(w)))
        .collect();

    assert_eq!(missing, Vec::<&&[&str]>::new());
}
