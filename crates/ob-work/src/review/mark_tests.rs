//! `review mark` against what the TypeScript code did over a real repository: `tests/golden/review-mark.json`, seven runs. The tree hashes
//! are git's, so the recording and this test agree only when git computes the same tree from the same files.

use std::path::{Path, PathBuf};
use std::process::Command;

use ob_cli::Env;
use pretty_assertions::assert_eq;
use serde_json::Value;

use super::mark::run;
use crate::{Exit, Io};

const NOW_MS: u64 = 1_800_000_000_000;

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/review-mark.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
}

fn git(dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .expect("git runs");

    assert!(
        done.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
}

/// The repository the recording used: two committed files.
fn repository(dir: &Path) {
    std::fs::create_dir_all(dir.join("sub")).expect("folders");
    std::fs::write(dir.join("a.txt"), "one\n").expect("a");
    std::fs::write(dir.join("sub/b.txt"), "two\n").expect("b");
    git(dir, &["init", "-q"]);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "one"]);
}

fn stored(path: &Path, repo: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|text| {
        text.replace(&repo.display().to_string(), "<repo>")
            .replace(&format!("\"markedAt\":{NOW_MS}"), "\"markedAt\":<at>")
    })
}

/// Lay out one recorded case's folders and files, and the environment it ran in.
fn setup(case: &Value, base: &Path) -> Env {
    let repo = base.join("repo");
    let root = base.join("root");
    let ws = case["ws"].as_str().unwrap_or("none");

    repository(&repo);
    std::fs::create_dir_all(base.join("outside")).expect("outside");

    if case["dirty"] == true {
        std::fs::write(repo.join("a.txt"), "changed\n").expect("change");
        std::fs::write(repo.join("new.txt"), "untracked\n").expect("untracked");
    }

    for (key, folder) in [("reviewedBefore", "review"), ("factsBefore", "progress")] {
        if let Some(text) = case[key].as_str() {
            let meta = root.join(".overbridge").join(folder);

            std::fs::create_dir_all(&meta).expect("folder");
            std::fs::write(
                meta.join(format!("{ws}.json")),
                text.replace("<repo>", &repo.display().to_string()),
            )
            .expect("before");
        }
    }

    Env {
        cwd: if case["outside"] == true {
            base.join("outside")
        } else {
            repo
        },
        root,
        name: case["ws"].as_str().map(str::to_owned),
    }
}

#[test]
fn every_recorded_mark_writes_what_typescript_did() {
    let golden = golden();

    for case in golden["cases"].as_array().expect("cases") {
        let name = case["name"].as_str().expect("name");
        let temp = tempfile::tempdir().expect("temp dir");
        let base: PathBuf = temp.path().canonicalize().expect("canonical");
        let env = setup(case, &base);
        let ws = case["ws"].as_str().unwrap_or("none");
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env,
            &[],
            &mut Io {
                now_ms: NOW_MS,
                out: &mut out,
                err: &mut err,
            },
            &super::mark::process(),
        );
        let printed = String::from_utf8(out).expect("utf8");
        let want = if case["ok"] == true {
            (
                Exit::Code(0),
                format!("{}\n", case["out"].as_str().expect("out")),
            )
        } else {
            (Exit::Fallback, String::new())
        };

        assert_eq!((exit, printed), want, "{name}");

        for (key, folder) in [("reviewedAfter", "review"), ("factsAfter", "progress")] {
            let file = env.meta().join(folder).join(format!("{ws}.json"));

            assert_eq!(
                stored(&file, &base.join("repo")).as_deref(),
                case[key].as_str(),
                "{name} {folder}"
            );
        }
    }
}
