//! `GET /view/diff/<ws>`: the diff of a workspace's repo folders, read in obd for every frontend.
//!
//! The pure parts (the diff host and the hunk patch) are in `ob-action`. A hunk is applied by the `diff-patch` action, a command the
//! daemon runs; this module reads and watches. A workspace a frontend has read is looked at every `POLL`, and one `diff:<ws>` event
//! tells the frontends when it moved, whoever moved it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ob_action::{DiffHost, DiffView, Failure, Git as _, HeldMark, Scope, SystemGit, Tier};
use ob_cli::Env;
use ob_cli::diff_settings::settings_for;
use ob_findings::held::{Read, Severity, read_held};
use ob_proto::gui::Risk;
use serde::Deserialize as _;
use serde_json::{Value, json};

use crate::diff_notes::notes_of;
use crate::handler::Reply;

/// The prefix of the route.
const PREFIX: &str = "/view/diff/";

/// How long one `git` read may take.
const GIT_LIMIT: Duration = Duration::from_secs(10);

/// How often a watched workspace's diff is read again.
const POLL: Duration = Duration::from_secs(2);

/// How long after its last read a workspace's diff stays watched.
const WATCH_TTL: Duration = Duration::from_secs(300);

/// The workspace a `GET /view/diff/<ws>` path names.
#[must_use]
pub fn diff_of(path: &str) -> Option<&str> {
    path.strip_prefix(PREFIX)
        .filter(|name| !name.is_empty() && !name.contains('/'))
}

/// The event key of a workspace's diff.
#[must_use]
pub fn diff_key(ws: &str) -> String {
    format!("diff:{ws}")
}

/// The diff host over the workspaces root.
#[derive(Clone)]
pub struct DiffHandle {
    root: PathBuf,
    host: Arc<DiffHost<SystemGit>>,
}

impl std::fmt::Debug for DiffHandle {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("DiffHandle").finish_non_exhaustive()
    }
}

impl DiffHandle {
    /// A host over the workspaces in `root`.
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        let held_root = root.clone();
        let risk_root = root.clone();
        let host = DiffHost::new(root.clone(), SystemGit::new(GIT_LIMIT), 0)
            .with_context(context_of(root.clone()))
            .with_held(move |ws| held_marks(&held_root, ws))
            .with_risks(move |ws| risk_marks(&risk_root, ws));
        Self {
            host: Arc::new(host),
            root,
        }
    }

    /// The workspaces root the handle reads under.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn view(&self, ws: &str, scope: Scope, at: Option<u64>) -> Result<Value, Failure> {
        let mut view = if scope == Scope::Turn {
            let meta = crate::files::meta_dir(self.host.root());
            crate::diff_turn::view(&self.host, &meta, ws, at)?
        } else {
            let pr_base = match scope {
                Scope::Branch | Scope::Committed => self.pr_base(ws)?,
                Scope::Uncommitted | Scope::Turn => None,
            };
            self.host
                .view_against(ws, scope, pr_base.as_deref(), Instant::now())?
        };
        self.annotate(ws, &mut view);
        serde_json::to_value(view).map_err(|error| Failure::new(error.to_string()))
    }

    /// A review workspace's PR base; a branch scope compares with it instead of the default branch.
    fn pr_base(&self, ws: &str) -> Result<Option<String>, Failure> {
        ob_view::read::review_base(&crate::files::meta_dir(self.host.root()), ws)
            .map_err(|error| Failure::new(error.to_string()))
    }

    /// Adds what the noise analysis says about each repo's diff. The root config is read each time, so an edit applies at once.
    fn annotate(&self, ws: &str, view: &mut DiffView) {
        let root = self.host.root();
        let env = env_of(root);
        let layers = ob_config::load_root_layers(&root.join("config.yml")).ok();
        for repo in &mut view.repos {
            let dir = root.join(ws).join(&repo.repo);
            let settings = settings_for(&env, layers.as_ref(), &dir, &repo.repo);
            repo.notes = notes_of(&repo.diff, settings);
        }
    }

    fn changed(&self) -> Vec<String> {
        self.host.changed(Instant::now(), WATCH_TTL)
    }
}

fn env_of(root: &Path) -> Env {
    Env {
        root: root.to_path_buf(),
        cwd: root.to_path_buf(),
        name: None,
    }
}

/// The most context either focused view of the repo at a folder keeps.
fn context_of(root: PathBuf) -> impl Fn(&Path) -> u32 + Send + Sync + 'static {
    move |dir| {
        let repo = dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let layers = ob_config::load_root_layers(&root.join("config.yml")).ok();
        let settings = settings_for(&env_of(&root), layers.as_ref(), dir, repo);
        settings.context.max(settings.relaxed)
    }
}

fn risk_marks(root: &Path, ws: &str) -> Vec<Risk> {
    let Ok(text) = std::fs::read_to_string(crate::files::meta_dir(root).join("state.json")) else {
        return Vec::new();
    };
    let Ok(state) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let Some(mark) = state
        .get("workspaces")
        .and_then(|all| all.get(ws))
        .and_then(|record| record.get("localReview"))
    else {
        return Vec::new();
    };
    let Some(risks) = mark
        .get("risks")
        .and_then(|list| Vec::<Risk>::deserialize(list).ok())
    else {
        return Vec::new();
    };
    let git = SystemGit::new(GIT_LIMIT);
    let moved = |repo: &str| {
        let Some(marked) = mark
            .get("heads")
            .and_then(|heads| heads.get(repo))
            .and_then(Value::as_str)
        else {
            return false;
        };
        git.run(&root.join(ws).join(repo), &["rev-parse", "HEAD"], "")
            .is_ok_and(|head| head.trim() != marked)
    };
    let mut heads = std::collections::HashMap::new();
    risks
        .into_iter()
        .filter(|risk| {
            !*heads
                .entry(risk.repo.clone())
                .or_insert_with(|| moved(&risk.repo))
        })
        .collect()
}

/// The findings held for `ws`, on the repo folder their PR is from.
fn held_marks(root: &Path, ws: &str) -> Vec<HeldMark> {
    let Read::Held(held) = read_held(&crate::files::meta_dir(root), ws) else {
        return Vec::new();
    };
    if held.findings.is_empty() {
        return Vec::new();
    }
    let git = SystemGit::new(GIT_LIMIT);
    let ask = |dir: &Path, args: &[&str]| {
        git.run(dir, args, "")
            .ok()
            .map(|text| text.trim().to_owned())
    };
    let repo = review_repo(&root.join(ws), &held.slug, ask);
    let stale = repo.as_ref().is_some_and(|(_, dir)| {
        !held.head.is_empty() && ask(dir, &["rev-parse", "HEAD"]).as_ref() != Some(&held.head)
    });
    let name = repo.map_or_default(|(name, _)| name);
    held.findings
        .into_iter()
        .map(|found| HeldMark {
            repo: name.clone(),
            file: found.file,
            line: usize::try_from(found.line).unwrap_or(0),
            severity: match found.severity {
                Severity::ChangeRequested => Tier::ChangeRequested,
                Severity::Nit => Tier::Nit,
                Severity::Future => Tier::Future,
            },
            keep: found.keep,
            stale,
            summary: found.summary,
        })
        .collect()
}

/// The repo folder of the workspace at `ws` whose `origin` is `slug`, or its only one.
fn review_repo(
    ws: &Path,
    slug: &str,
    ask: impl Fn(&Path, &[&str]) -> Option<String>,
) -> Option<(String, PathBuf)> {
    let repos: Vec<(String, PathBuf)> = std::fs::read_dir(ws)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join(".git").exists())
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .collect();
    if let [only] = repos.as_slice() {
        return Some(only.clone());
    }
    let wanted = slug.to_lowercase();
    repos.into_iter().find(|(_, dir)| {
        ask(dir, &["remote", "get-url", "origin"]).is_some_and(|url| {
            let url = url.to_lowercase();
            let path = url.strip_suffix(".git").unwrap_or(&url);
            path.strip_suffix(&wanted)
                .is_some_and(|host| host.ends_with(['/', ':']))
        })
    })
}

/// The scope `?scope=` names; the uncommitted diff when the query names none it knows.
#[must_use]
pub fn scope_of(query: Option<&str>) -> Scope {
    query
        .into_iter()
        .flat_map(|text| text.split('&'))
        .find_map(|pair| Scope::from_word(pair.strip_prefix("scope=")?))
        .unwrap_or_default()
}

/// The turn `?at=` names, by when it began (ms).
#[must_use]
pub fn at_of(query: Option<&str>) -> Option<u64> {
    query
        .into_iter()
        .flat_map(|text| text.split('&'))
        .find_map(|pair| pair.strip_prefix("at=")?.parse().ok())
}

/// Answers one `GET /view/diff/<ws>`.
pub async fn answer(handle: &DiffHandle, ws: &str, query: Option<&str>) -> Reply {
    let (scope, at) = (scope_of(query), at_of(query));
    let (worker, name) = (handle.clone(), ws.to_owned());
    match tokio::task::spawn_blocking(move || worker.view(&name, scope, at)).await {
        Ok(Ok(view)) => Reply::json(200, &view),
        Ok(Err(error)) => Reply::json(404, &json!({ "error": error.to_string() })),
        Err(_) => Reply::json(500, &json!({ "error": "diff read aborted" })),
    }
}

/// Looks at the watched diffs every `POLL` and hands the key of each workspace that moved to `publish`. Never returns.
pub async fn watch(handle: DiffHandle, publish: impl Fn(&str) + Send + Sync + 'static) {
    let mut tick = tokio::time::interval(POLL);
    loop {
        tick.tick().await;
        let worker = handle.clone();
        let Ok(moved) = tokio::task::spawn_blocking(move || worker.changed()).await else {
            continue;
        };
        for ws in moved {
            publish(&diff_key(&ws));
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[test]
    fn held_findings_name_the_repo_of_their_pr_and_say_when_the_checkout_left_their_commit() {
        let root = tempfile::tempdir().expect("tempdir");
        let ws = root.path().join("w");
        for (name, origin) in [
            ("lib", "git@github.com:o/lib.git"),
            ("app", "https://github.com/o/app"),
        ] {
            let repo = ws.join(name);
            std::fs::create_dir_all(&repo).expect("repo dir");
            let git = |args: &[&str]| SystemGit::new(GIT_LIMIT).run(&repo, args, "").expect("git");
            git(&["init", "-q"]);
            git(&["remote", "add", "origin", origin]);
        }
        let held = root.path().join(".overbridge").join("review-held");
        std::fs::create_dir_all(&held).expect("held dir");
        std::fs::write(
            held.join("w.json"),
            r#"{"slug":"o/app","pr":1,"head":"abc","findings":[{"id":0,"severity":"nit","file":"a.rs","line":3,"summary":"s","keep":true}]}"#,
        )
        .expect("held file");

        let marks = held_marks(root.path(), "w");

        assert_eq!(
            marks,
            [HeldMark {
                repo: "app".to_owned(),
                file: "a.rs".to_owned(),
                line: 3,
                severity: Tier::Nit,
                keep: true,
                stale: true,
                summary: "s".to_owned(),
            }]
        );
    }

    #[test]
    fn risk_marks_drop_those_of_a_repo_that_moved_past_the_marked_commit() {
        let root = tempfile::tempdir().expect("tempdir");
        for name in ["kept", "moved"] {
            let repo = root.path().join("w").join(name);
            std::fs::create_dir_all(&repo).expect("repo dir");
            let git = |args: &[&str]| SystemGit::new(GIT_LIMIT).run(&repo, args, "").expect("git");
            git(&["init", "-q"]);
            git(&[
                "-c",
                "user.email=t@example.com",
                "-c",
                "user.name=t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "first",
            ]);
        }
        let head = SystemGit::new(GIT_LIMIT)
            .run(
                &root.path().join("w").join("kept"),
                &["rev-parse", "HEAD"],
                "",
            )
            .expect("head");
        let meta = root.path().join(".overbridge");
        std::fs::create_dir_all(&meta).expect("meta dir");
        std::fs::write(
            meta.join("state.json"),
            json!({ "workspaces": { "w": { "localReview": {
                "heads": { "kept": head.trim(), "moved": "0000" },
                "risks": [
                    { "repo": "kept", "file": "a.rs", "lines": [1, 4], "why": "locks" },
                    { "repo": "moved", "file": "b.rs", "why": "gone" },
                ],
            } } } })
            .to_string(),
        )
        .expect("state file");

        assert_eq!(
            risk_marks(root.path(), "w"),
            [Risk {
                repo: "kept".to_owned(),
                file: "a.rs".to_owned(),
                lines: Some((1, 4)),
                why: "locks".to_owned(),
            }]
        );
    }

    /// Whether `gen.txt` is hidden in a workspace whose root config is `root_yml` and whose repo config is `repo_yml`.
    fn hidden_under(root_yml: &str, repo_yml: &str) -> Option<bool> {
        let root = tempfile::tempdir().expect("tempdir");
        let repo = root.path().join("w").join("r");
        std::fs::create_dir_all(&repo).expect("repo dir");
        std::fs::write(root.path().join("config.yml"), root_yml).expect("root config");
        let git = |args: &[&str]| SystemGit::new(GIT_LIMIT).run(&repo, args, "").expect("git");
        git(&["init", "-q"]);
        std::fs::write(repo.join("gen.txt"), "one\n").expect("write");
        git(&["add", "gen.txt"]);
        git(&[
            "-c",
            "user.email=t@example.com",
            "-c",
            "user.name=t",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "first",
        ]);
        std::fs::write(repo.join("gen.txt"), "two\n").expect("edit");
        if !repo_yml.is_empty() {
            std::fs::write(repo.join("overbridge.yml"), repo_yml).expect("repo config");
        }

        let view = DiffHandle::new(root.path().to_path_buf())
            .view("w", Scope::Uncommitted, None)
            .expect("view");

        view["repos"][0]["notes"]["files"][0]["hidden"].as_bool()
    }

    #[rstest]
    #[case::a_root_glob_hides("defaults:\n  diff:\n    generated: [\"gen.txt\"]\n", "", true)]
    #[case::no_glob("", "", false)]
    #[case::a_repo_cannot_hide_its_own_file("", "diff:\n  generated: [\"gen.txt\"]\n", false)]
    fn only_the_root_config_says_what_is_generated(
        #[case] root_yml: &str,
        #[case] repo_yml: &str,
        #[case] want: bool,
    ) {
        assert_eq!(hidden_under(root_yml, repo_yml), Some(want));
    }

    #[rstest]
    #[case("/view/diff/w1", Some("w1"))]
    #[case("/view/diff/", None)]
    #[case("/view/diff/a/b", None)]
    #[case("/view/top/w1", None)]
    fn the_route_names_one_workspace(#[case] path: &str, #[case] want: Option<&str>) {
        assert_eq!(diff_of(path), want);
    }

    #[rstest]
    #[case(None, Scope::Uncommitted)]
    #[case(Some("scope=branch"), Scope::Branch)]
    #[case(Some("x=1&scope=branch"), Scope::Branch)]
    #[case(Some("scope=uncommitted"), Scope::Uncommitted)]
    #[case(Some("scope=committed"), Scope::Committed)]
    #[case(Some("scope=turn&at=7"), Scope::Turn)]
    #[case(Some("scope=tree"), Scope::Uncommitted)]
    fn the_query_picks_the_scope(#[case] query: Option<&str>, #[case] want: Scope) {
        assert_eq!(scope_of(query), want);
    }

    #[rstest]
    #[case(None, None)]
    #[case(Some("scope=turn"), None)]
    #[case(Some("scope=turn&at=7"), Some(7))]
    #[case(Some("at=soon"), None)]
    fn the_query_names_the_turn(#[case] query: Option<&str>, #[case] want: Option<u64>) {
        assert_eq!(at_of(query), want);
    }

    #[test]
    fn a_review_workspace_diffs_its_branch_against_the_listed_pr_base() {
        let root = tempfile::tempdir().expect("tempdir");
        let repo = root.path().join("w").join("r");
        let meta = crate::files::meta_dir(root.path());
        std::fs::create_dir_all(&repo).expect("repo dir");
        std::fs::create_dir_all(&meta).expect("meta dir");
        let git = |args: &[&str]| {
            let ran = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args([
                    "-c",
                    "user.email=t@example.com",
                    "-c",
                    "user.name=t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .status()
                .expect("git");
            assert!(ran.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        for (file, base) in [("first", "main"), ("lower", "feat/a"), ("upper", "feat/b")] {
            std::fs::write(repo.join(file), "x\n").expect("write");
            git(&["add", file]);
            git(&["commit", "-q", "-m", file]);
            git(&["update-ref", &format!("refs/remotes/origin/{base}"), "HEAD"]);
        }
        let state = json!({"version": 1, "workspaces": {"w": {"repos": {},
            "review": {"slug": "o/r", "pr": 3, "status": "ready", "since": "t"}}}});
        let list = json!({"at": 1, "rows": [{"repo": "o/r", "number": 3, "base": "feat/a"}]});
        std::fs::write(meta.join("state.json"), state.to_string()).expect("state");
        std::fs::write(meta.join("prlist-reviews.json"), list.to_string()).expect("list");

        let view = DiffHandle::new(root.path().to_path_buf())
            .view("w", Scope::Branch, None)
            .expect("view");
        let diff: ob_proto::gui::Diff = serde_json::from_value(view).expect("wire");

        assert_eq!(
            diff.repos
                .iter()
                .map(|part| (
                    part.base.as_deref(),
                    part.diff.contains("b/lower"),
                    part.diff.contains("b/upper")
                ))
                .collect::<Vec<_>>(),
            [(Some("origin/feat/a"), false, true)]
        );
    }
}
