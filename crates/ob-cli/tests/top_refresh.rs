//! `top refresh` against the cache files the TypeScript refresh wrote: the goldens in `tests/golden/top-refresh*` were recorded
//! from it (`UPDATE_GOLDEN` runs of the TS CLI, before it was deleted) over the `top-root`, `top-pr-root`, `top-btn-root` and
//! `top-rule-root` fixtures, with `top-pr-gh` as the fake `gh`.

#![cfg(test)]

use ob_cli::Env;
use ob_cli::GitCli;
use ob_cli::prlist_refresh::{CommandGh, Done, Gh};
use ob_cli::refresh::Exit;
use ob_cli::refresh::run;
use ob_cli::top_refresh::run_with;
use pretty_assertions::assert_eq;
use rstest::rstest;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A `gh` that answers from the files `top-pr-gh/gh` reads: the same ones the TypeScript parity test serves.
struct FileGh {
    dir: PathBuf,
}

impl Gh for FileGh {
    /// A button's `env ... sh -c` runs for real, in the worktree; every other command is answered from files.
    fn run_in(&self, cmd: &[String], dir: &Path, limit: Duration) -> Option<Done> {
        if cmd.first().is_some_and(|program| program == "env") {
            CommandGh.run_in(cmd, dir, limit)
        } else {
            self.run(cmd, limit)
        }
    }

    fn run(&self, cmd: &[String], _limit: Duration) -> Option<Done> {
        let words: Vec<&str> = cmd.iter().map(String::as_str).collect();
        let file = match words.as_slice() {
            ["gh", "pr", "view", number, ..] => format!("view-{number}.json"),
            ["gh", "issue", "view", number, ..] => format!("title-{number}.txt"),
            ["jira", "issue", "view", key, ..] => format!("jira-{key}.json"),
            ["gh", "api", "graphql", rest @ ..] => {
                let number = rest.iter().find_map(|word| word.strip_prefix("number="))?;

                format!("threads-{number}.json")
            }
            ["gh", "api", path, ..] if path.starts_with("repos/") => {
                let last = path.rsplit('/').next()?;

                if path.contains("/issues/") {
                    format!("issue-{last}.json")
                } else {
                    format!("rest-{last}.json")
                }
            }
            _ => return None,
        };
        let found = std::fs::read_to_string(self.dir.join(file)).ok();

        Some(Done {
            ok: found.is_some(),
            code: Some(i32::from(found.is_none())),
            stdout: found.unwrap_or_default().trim().to_owned(),
            stderr: String::new(),
        })
    }

    fn var(&self, _key: &str) -> Option<String> {
        None
    }

    fn now(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .unwrap_or_default()
    }
}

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
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The run-dependent parts of a cache: the clock, the temp root and a REST check's time.
fn masked(text: &str, root: &str, ws: &str) -> String {
    text.lines()
        .map(|line| {
            if let Some((before, rest)) = line.split_once("\"at\": ") {
                let comma = if rest.ends_with(',') { "," } else { "" };

                format!("{before}\"at\": 0{comma}")
            } else if ws == "restopen" && line.starts_with("  \"restCheckedAt\": ") {
                let comma = if line.ends_with(',') { "," } else { "" };

                format!("  \"restCheckedAt\": 0{comma}")
            } else {
                line.replace(root, "<root>")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// Every `"at": <ms>` of a store as `0`, as `storesOf` in the TypeScript test does.
fn mask_clock(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    text.lines()
        .map(|line| match line.split_once("\"at\": ") {
            Some((before, _)) => format!("{before}\"at\": 0"),
            None => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

#[rstest]
#[case("single")]
#[case("failing")]
#[case("stack")]
#[case("merged")]
#[case("two")]
#[case("restmerged")]
#[case("restopen")]
#[case("restrecent")]
#[case("nourl")]
#[case("ghitem")]
#[case("ghnolineage")]
#[case("jiraitem")]
#[case("noid")]
#[case("ghpr")]
#[case("cached")]
fn claimed_prs_write_what_typescript_writes(#[case] ws: &str) {
    check("top-pr-root", "top-refresh-prs", ws);
}

#[rstest]
#[case("rbranch")]
#[case("ritem")]
#[case("rtype")]
#[case("rlabel")]
#[case("rnone")]
fn priority_rules_write_what_typescript_writes(#[case] ws: &str) {
    check("top-rule-root", "top-refresh-rules", ws);
}

#[rstest]
#[case("bpr")]
#[case("bnopr")]
#[case("breuse")]
#[case("bstale")]
fn buttons_write_what_typescript_writes(#[case] ws: &str) {
    check("top-btn-root", "top-refresh-buttons", ws);
}

/// `top refresh --ws <ws>` over a copy of the `fixture` root, against the goldens in `out`.
fn check(fixture: &str, out: &str, ws: &str) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("root");
    copy(&golden().join(fixture), &root);
    let env = Env {
        cwd: root.clone(),
        root: root.clone(),
        name: None,
    };
    let gh = FileGh {
        dir: golden().join("top-pr-gh"),
    };
    let mut logged = Vec::new();

    let exit = run_with(&env, &["--ws", ws], &gh, &mut |line| {
        logged.push(line.to_owned());
    });
    let written = std::fs::read_to_string(root.join(format!(".overbridge/top/{ws}.json"))).unwrap();
    let cache: serde_json::Value = serde_json::from_str(&written).unwrap();
    let message: Vec<String> = cache
        .get("message")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .into_iter()
        .collect();

    let stores = ["titles.json", "lineage.json"]
        .map(|name| {
            mask_clock(
                &std::fs::read_to_string(root.join(".overbridge").join(name)).unwrap_or_default(),
            )
        })
        .join("---\n");
    let golden_file =
        |name: String| std::fs::read_to_string(golden().join(out).join(name)).unwrap();

    assert_eq!(
        (
            exit,
            logged,
            masked(&written, root.to_str().unwrap(), ws),
            stores
        ),
        (
            Exit::Code(0),
            message,
            golden_file(format!("{ws}.json")),
            golden_file(format!("{ws}.stores.json"))
        )
    );
}

#[rstest]
#[case(&["top", "refresh", "--ws", "ws"], "ws", "top-refresh.json")]
#[case(&["top", "refresh", "--force", "--ws", "ws"], "ws", "top-refresh.json")]
#[case(&["top", "refresh", "--ws", "bare"], "bare", "top-refresh-bare.json")]
fn the_no_pr_refresh_writes_what_typescript_writes(
    #[case] args: &[&str],
    #[case] ws: &str,
    #[case] file: &str,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("root");
    copy(&golden().join("top-root"), &root);
    let env = Env {
        cwd: root.clone(),
        root: root.clone(),
        name: None,
    };
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let mut logged = Vec::new();

    let exit = run(&env, &GitCli, &args, &mut |line| {
        logged.push(line.to_owned());
    });
    let written = std::fs::read_to_string(root.join(format!(".overbridge/top/{ws}.json"))).unwrap();
    let masked: Vec<&str> = written
        .lines()
        .map(|line| {
            if line.starts_with("  \"at\": ") {
                "  \"at\": 0,"
            } else {
                line
            }
        })
        .collect();

    assert_eq!(
        (exit, logged.is_empty(), masked.join("\n") + "\n"),
        (
            Exit::Code(0),
            true,
            std::fs::read_to_string(golden().join(file)).unwrap()
        )
    );
}

#[test]
fn a_refresh_with_no_workspace_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("root");
    copy(&golden().join("top-root"), &root);
    let env = Env {
        cwd: root.clone(),
        root,
        name: None,
    };
    let args = ["top".to_owned(), "refresh".to_owned()];

    assert_eq!(run(&env, &GitCli, &args, &mut |_| {}), Exit::Code(1));
}
