//! `GET /view/diff/<ws>`: the diff of a workspace's repo folders, read in obd for every frontend.
//!
//! The pure parts (the diff host and the hunk patch) are in `ob-action`. A hunk is applied by the `diff-patch` action, a command the
//! daemon runs; this module reads and watches. A workspace a frontend has read is looked at every `POLL`, and one `diff:<ws>` event
//! tells the frontends when it moved, whoever moved it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ob_action::{DiffHost, DiffView, Failure, Scope, SystemGit};
use ob_cli::Env;
use ob_cli::diff_settings::settings_for;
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
        Self {
            host: Arc::new(
                DiffHost::new(root.clone(), SystemGit::new(GIT_LIMIT), 0)
                    .with_context(context_of(root.clone())),
            ),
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
    use ob_action::Git as _;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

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
