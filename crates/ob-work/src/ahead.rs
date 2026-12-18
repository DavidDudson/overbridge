//! `overbridge ahead [--json]`: the workspaces whose branch is ahead of the default branch.
//!
//! A read TypeScript derives more from than this reads (an unregistered repo, an unknown default branch, a workspace
//! name whose sort order is not known here, a state file it cannot parse) is left to TypeScript.

use std::path::Path;

use ob_cli::Env;
use ob_cli::natural;
use serde_json::{Map, Value, json};

use crate::git::AheadGit;
use crate::{Exit, Io};

/// Most commit subjects a row lists.
const MAX_SUBJECTS: usize = 10;

struct Row {
    json: Map<String, Value>,
}

impl Row {
    fn text(&self, key: &str) -> String {
        self.json
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }

    fn cells(&self) -> Vec<String> {
        let num = |key: &str| {
            self.json
                .get(key)
                .and_then(Value::as_u64)
                .map_or_else(String::new, |count| count.to_string())
        };
        let last: String = self.text("lastCommit").chars().take(10).collect();
        let dirty = self.json.get("dirty").and_then(Value::as_bool) == Some(true);

        vec![
            self.text("ws"),
            self.text("repo"),
            self.text("branch"),
            num("ahead"),
            num("behind"),
            self.json
                .get("pr")
                .and_then(Value::as_u64)
                .map_or_else(String::new, |count| format!("#{count}")),
            last,
            if dirty { "dirty" } else { "" }.to_owned(),
        ]
    }
}

/// The default branch of `repo`: its `repos.toml` entry, else the bare clone's HEAD. None when TypeScript must judge.
pub(crate) fn default_branch(env: &Env, git: &dyn AheadGit, repo: &str) -> Option<String> {
    let text = std::fs::read_to_string(env.root.join("repos.toml")).ok()?;
    let data: toml::Table = toml::from_str(&text).ok()?;
    let spec = data.get("repos")?.as_table()?.get(repo)?.as_table()?;

    if let Some(toml::Value::String(branch)) = spec.get("default_branch") {
        return Some(branch.clone()).filter(|branch| !branch.is_empty());
    }
    let bare = env.root.join(".bare").join(format!("{repo}.git"));

    git.out(&bare, &["symbolic-ref", "--short", "HEAD"])
        .filter(|branch| !branch.is_empty())
}

fn count(git: &dyn AheadGit, wt: &Path, range: &str) -> Option<u64> {
    let count = git.out(wt, &["rev-list", "--count", range])?;

    count
        .bytes()
        .all(|branch| branch.is_ascii_digit())
        .then(|| count.parse().ok())?
}

/// A case TypeScript must judge.
#[derive(Debug, Clone, Copy)]
struct LeftToTypeScript;

/// One worktree's row: Ok(None) when it is not ahead or cannot be read, Err when TypeScript must judge.
fn row(
    env: &Env,
    git: &dyn AheadGit,
    ws: &str,
    repo: &str,
    pr: Option<u64>,
) -> Result<Option<Row>, LeftToTypeScript> {
    let wt = env.root.join(ws).join(repo);

    if !wt.exists() {
        return Ok(None);
    }
    let branch = git.head(&wt);
    let base = format!(
        "origin/{}",
        default_branch(env, git, repo).ok_or(LeftToTypeScript)?
    );

    if branch == "HEAD" || format!("origin/{branch}") == base {
        return Ok(None);
    }
    let ahead = count(git, &wt, &format!("{base}..HEAD"));
    let behind = count(git, &wt, &format!("HEAD..{base}"));

    let (Some(ahead @ 1..), Some(behind)) = (ahead, behind) else {
        return Ok(None);
    };
    let subjects: Vec<String> = git
        .out(
            &wt,
            &[
                "log",
                &format!("-{MAX_SUBJECTS}"),
                "--format=%s",
                &format!("{base}..HEAD"),
            ],
        )
        .unwrap_or_default()
        .split('\n')
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .collect();
    let last = git
        .out(&wt, &["log", "-1", "--format=%aI"])
        .unwrap_or_default();
    let mut fields = Map::new();

    for (key, value) in [
        ("ws", json!(ws)),
        ("repo", json!(repo)),
        ("branch", json!(branch)),
        ("session", json!(ws)),
        ("base", json!(base)),
        ("ahead", json!(ahead)),
        ("behind", json!(behind)),
        ("subjects", json!(subjects)),
        ("lastCommit", json!(last)),
        ("dirty", json!(git.dirty(&wt))),
    ] {
        fields.insert(key.to_owned(), value);
    }

    if let Some(pr) = pr {
        fields.insert("pr".to_owned(), json!(pr));
    }

    Ok(Some(Row { json: fields }))
}

fn rows(env: &Env, git: &dyn AheadGit) -> Option<Vec<Row>> {
    let state: Value =
        serde_json::from_str(&std::fs::read_to_string(env.meta().join("state.json")).ok()?).ok()?;
    let workspaces = state.get("workspaces")?.as_object()?;
    let mut names: Vec<&String> = workspaces.keys().collect();

    if !names.iter().all(|count| natural::judgeable(count)) {
        return None;
    }
    names.sort_by(|left, right| natural::compare(left, right));
    let mut out = Vec::new();

    for ws in names {
        let entry = workspaces.get(ws)?.as_object()?;

        if entry.get("iceboxed").is_some_and(|value| !value.is_null()) {
            continue;
        }
        let Some(repos) = entry.get("repos").and_then(Value::as_object) else {
            continue;
        };

        for (repo, claim) in repos {
            let pr = claim.get("pr").and_then(Value::as_u64);

            if let Some(row) = row(env, git, ws, repo, pr).ok()? {
                out.push(row);
            }
        }
    }

    Some(out)
}

/// `ahead`'s text, or None to leave it to TypeScript.
pub(crate) fn render(env: &Env, git: &dyn AheadGit, json: bool) -> Option<String> {
    let rows = rows(env, git)?;

    if json {
        let rows: Vec<Value> = rows
            .into_iter()
            .map(|row| Value::Object(row.json))
            .collect();

        return Some(format!(
            "{}\n",
            serde_json::to_string_pretty(&Value::Array(rows)).ok()?
        ));
    }

    if rows.is_empty() {
        return Some("no workspace is ahead of its default branch\n".to_owned());
    }
    let cells: Vec<Vec<String>> = rows.iter().map(Row::cells).collect();

    Some(ob_cli::table::render(
        &[
            "ws",
            "repo",
            "branch",
            "ahead",
            "behind",
            "pr",
            "last commit",
            "",
        ],
        &cells,
    ))
}

/// Run `ahead` with its arguments after the command word.
pub(crate) fn run(env: &Env, git: &dyn AheadGit, args: &[&str], io: &mut Io<'_>) -> Exit {
    let json = match args {
        [] => false,
        ["--json"] => true,
        _ => return Exit::Fallback,
    };
    let Some(text) = render(env, git, json) else {
        return Exit::Fallback;
    };

    match io.out.write_all(text.as_bytes()) {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::collections::HashMap;

    /// Answers by the git arguments joined with spaces; the worktree is ignored.
    struct Fake {
        head: &'static str,
        dirty: bool,
        answers: HashMap<&'static str, &'static str>,
    }

    impl AheadGit for Fake {
        fn head(&self, _: &Path) -> String {
            self.head.to_owned()
        }

        fn dirty(&self, _: &Path) -> bool {
            self.dirty
        }

        fn out(&self, _: &Path, args: &[&str]) -> Option<String> {
            self.answers
                .get(args.join(" ").as_str())
                .map(|text| (*text).to_owned())
        }
    }

    fn fake(ahead: &'static str) -> Fake {
        Fake {
            head: "feat/x",
            dirty: true,
            answers: HashMap::from([
                ("rev-list --count origin/main..HEAD", ahead),
                ("rev-list --count HEAD..origin/main", "2"),
                ("log -10 --format=%s origin/main..HEAD", "second\nfirst"),
                ("log -1 --format=%aI", "2026-12-16T10:00:00+10:00"),
            ]),
        }
    }

    fn root(state: &str) -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join(".overbridge")).expect("meta");
        std::fs::create_dir_all(dir.path().join("w10/app")).expect("wt");
        std::fs::create_dir_all(dir.path().join("w2/app")).expect("wt");
        std::fs::write(dir.path().join(".overbridge/state.json"), state).expect("state");
        std::fs::write(
            dir.path().join("repos.toml"),
            "[repos.app]\nurl = \"u\"\ndefault_branch = \"main\"\n",
        )
        .expect("repos");
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
        };

        (dir, env)
    }

    const STATE: &str = r#"{"version":1,"workspaces":{"w10":{"repos":{"app":{"branch":"feat/x","pr":7}}},"w2":{"repos":{"app":{"branch":"feat/x"}}},"cold":{"iceboxed":"2026","repos":{"app":{"branch":"b"}}}}}"#;

    #[test]
    fn rows_are_numeric_ordered_skip_iceboxed_and_print_the_table() {
        let (_d, env) = root(STATE);

        assert_eq!(
            render(&env, &fake("3"), false).expect("text"),
            "ws   repo  branch  ahead  behind  pr  last commit\nw2   app   feat/x  3      2           2026-12-16   dirty\nw10  app   feat/x  3      2       #7  2026-12-16   dirty\n"
        );
    }

    #[test]
    fn json_keeps_the_key_order_with_pr_last() {
        let (_d, env) = root(STATE);
        let text = render(&env, &fake("3"), true).expect("json");
        let second: Value = serde_json::from_str(&text).expect("parse");
        let keys: Vec<&str> = second
            .get(1)
            .and_then(Value::as_object)
            .expect("row")
            .keys()
            .map(String::as_str)
            .collect();

        assert_eq!(
            keys,
            [
                "ws",
                "repo",
                "branch",
                "session",
                "base",
                "ahead",
                "behind",
                "subjects",
                "lastCommit",
                "dirty",
                "pr"
            ]
        );
    }

    #[test]
    fn nothing_ahead_says_so_and_json_is_an_empty_array() {
        let (_d, env) = root(STATE);

        assert_eq!(
            render(&env, &fake("0"), false).expect("text"),
            "no workspace is ahead of its default branch\n"
        );
        assert_eq!(render(&env, &fake("0"), true).expect("json"), "[]\n");
    }

    #[test]
    fn an_odd_workspace_name_or_unregistered_repo_is_left_to_typescript() {
        let (_d, env) = root(&STATE.replace("w10", "w\u{e9}"));
        assert_eq!(render(&env, &fake("3"), false), None);

        let (_d, env) =
            root(&STATE.replace("\"app\":{\"branch\":\"feat/x\",\"pr\":7}", "\"nope\":{}"));
        std::fs::create_dir_all(env.root.join("w10/nope")).expect("wt");
        assert_eq!(render(&env, &fake("3"), false), None);
    }
}
