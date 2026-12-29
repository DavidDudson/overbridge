//! `GET /view/diff/<ws>`: the diff of a workspace's repo folders, read in obd for every frontend.
//!
//! The diff host and the hunk patch are in `ob-worktree`, the pure hunk index in `ob_proto::gui`. A hunk is applied by the `diff-patch` action, a command the
//! daemon runs; this module reads and watches. A workspace a frontend has read is looked at every `POLL`, and one `diff:<ws>` event
//! tells the frontends when it moved, whoever moved it. A look runs git only when [`watch_stamp`] moved or the last read is `REREAD` old.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hyper::header::{ACCEPT, CONTENT_TYPE};
use hyper::{HeaderMap, Response};
use ob_action::{DiffView, EditedFile, Edits, FindingSeverity, HeldMark, Scope};
use ob_cli::Env;
use ob_cli::diff_settings::settings_for;
use ob_findings::held::{Read, Severity, read_held};
use ob_proto::gui::{DiffNotes, Risk};
use ob_proto::wire;
use ob_worktree::{DiffHost, Failure, Git as _, SystemGit, file_stamp, git_stamp};
use serde::Deserialize as _;
use serde_json::{Value, json};

use crate::daemon::reply;
use crate::diff_cache::{NotesCache, Source};
use crate::diff_items::add_items;
use crate::diff_notes::notes_of;
use crate::handler::Reply;
use crate::prlist_store::PrListStore;
use crate::upstream::{Body, full};

/// The prefix of the route.
const PREFIX: &str = "/view/diff/";

/// How long one `git` read may take.
const GIT_LIMIT: Duration = Duration::from_secs(10);

/// How often a watched workspace's diff is read again.
const POLL: Duration = Duration::from_secs(2);

/// The longest a watched diff goes unread; an edit made outside the agent moves nothing a stamp sees.
const REREAD: Duration = Duration::from_secs(30);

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
    pub(crate) host: Arc<DiffHost<SystemGit>>,
    lists: PrListStore,
    notes: Arc<NotesCache>,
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
        let stamp_root = root.clone();
        let host = DiffHost::new(root.clone(), SystemGit::new(GIT_LIMIT), 0)
            .with_context(context_of(root.clone()))
            .with_held(move |ws| held_marks(&held_root, ws))
            .with_risks(move |ws| risk_marks(&risk_root, ws))
            .with_stamp(REREAD, move |ws| Some(watch_stamp(&stamp_root, ws)));
        Self {
            host: Arc::new(host),
            root,
            lists: PrListStore::default(),
            notes: Arc::default(),
        }
    }

    #[must_use]
    pub fn with_lists(mut self, lists: PrListStore) -> Self {
        self.lists = lists;
        self
    }

    /// The workspaces root the handle reads under.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn view(&self, ws: &str, scope: Scope, at: Option<u64>) -> Result<DiffView, Failure> {
        let edits = edits_marks(self.host.root(), ws);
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
        view.edits = edits;
        Ok(view)
    }

    /// A review workspace's PR base; a branch scope compares with it instead of the default branch.
    fn pr_base(&self, ws: &str) -> Result<Option<String>, Failure> {
        let reviews = self.lists.lists().reviews;
        let meta = crate::files::meta_dir(self.host.root());

        ob_view::read::review_base(&meta, ws, reviews.as_deref())
            .map_err(|error| Failure::new(error.to_string()))
    }

    /// Adds what the noise analysis says about each repo's diff. The root config is read each time, so an edit applies at once.
    pub(crate) fn annotate(&self, ws: &str, view: &mut DiffView) {
        let root = self.host.root();
        let env = env_of(root);
        let layers = ob_config::load_root_layers(&root.join("config.yml")).ok();
        for repo in &mut view.repos {
            let dir = root.join(ws).join(&repo.repo);
            let settings = settings_for(&env, layers.as_ref(), &dir, &repo.repo);
            let source = Source {
                dir: &dir,
                diff: &repo.diff,
                settings: &settings,
            };
            repo.notes = self.notes.notes(source, || analysed(source));
        }
    }

    fn changed(&self) -> Vec<String> {
        self.host.changed(Instant::now(), WATCH_TTL)
    }
}

/// The notes of a repo's diff, and whether git answered for every part of them.
fn analysed(source: Source<'_>) -> (Option<DiffNotes>, bool) {
    let mut notes = notes_of(source.diff, source.settings.clone());
    let git = SystemGit::new(GIT_LIMIT);
    let whole = notes
        .as_mut()
        .is_none_or(|notes| add_items(source.dir, source.diff, notes, &git));
    (notes, whole)
}

pub(crate) fn env_of(root: &Path) -> Env {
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

fn edits_marks(root: &Path, ws: &str) -> Option<Edits> {
    let meta = crate::files::meta_dir(root);
    let text = std::fs::read_to_string(meta.join("diff-focus").join(format!("{ws}.json"))).ok()?;
    edits_in(&text, &root.join(ws))
}

fn edits_in(text: &str, ws_dir: &Path) -> Option<Edits> {
    let signal = serde_json::from_str::<Value>(text).ok()?;
    let paths = signal.get("recent")?.as_array()?;
    let in_repo = |path: &Value| {
        let inside = Path::new(path.as_str()?).strip_prefix(ws_dir).ok()?;
        let mut parts = inside.components();
        let repo = parts.next()?.as_os_str().to_str()?.to_owned();
        let path = parts.as_path().to_str().filter(|path| !path.is_empty())?;
        Some(EditedFile {
            repo,
            path: path.to_owned(),
        })
    };
    Some(Edits {
        seq: signal.get("seq")?.as_u64()?,
        latest: paths.first().and_then(in_repo),
        recent: paths.iter().filter_map(in_repo).collect(),
    })
}

/// What a watched diff is read from, as far as the file system alone can tell: the repos' git files, the edit signal and
/// log, the held findings, the review marks and the root config files.
fn watch_stamp(root: &Path, ws: &str) -> u64 {
    let meta = crate::files::meta_dir(root);
    let record = record_of(root, ws);
    let marked = ["localReview", "repos"].map(|key| {
        let value = record.as_ref().and_then(|record| record.get(key));
        value.map(Value::to_string)
    });
    let mut hasher = DefaultHasher::new();
    git_stamp(&root.join(ws)).hash(&mut hasher);
    edits_marks(root, ws)
        .map(|edits| edits.seq)
        .hash(&mut hasher);
    // The hook appends to the edit log for every agent edit; the edit signal above needs a mod.
    let files = [
        meta.join("diff-panel").join(format!("{ws}.edits.jsonl")),
        meta.join("review-held").join(format!("{ws}.json")),
        root.join("config.yml"),
        root.join("repos.toml"),
    ];
    files.map(|file| file_stamp(&file)).hash(&mut hasher);
    marked.hash(&mut hasher);
    hasher.finish()
}

fn record_of(root: &Path, ws: &str) -> Option<Value> {
    let text = std::fs::read_to_string(crate::files::meta_dir(root).join("state.json")).ok()?;
    let state = serde_json::from_str::<Value>(&text).ok()?;
    state.get("workspaces")?.get(ws).cloned()
}

fn risk_marks(root: &Path, ws: &str) -> Vec<Risk> {
    let Some(record) = record_of(root, ws) else {
        return Vec::new();
    };
    let git = SystemGit::new(GIT_LIMIT);
    let run = |repo: &str, args: &[&str]| git.run(&root.join(ws).join(repo), args, "");
    current_risks(
        &record,
        &|repo| run(repo, &["rev-parse", "HEAD"]).ok(),
        &|repo, file| run(repo, &["diff", "--quiet", "HEAD", "--", file]).is_err(),
    )
}

fn current_risks(
    record: &Value,
    head_of: &dyn Fn(&str) -> Option<String>,
    edited: &dyn Fn(&str, &str) -> bool,
) -> Vec<Risk> {
    let Some(mark) = record.get("localReview") else {
        return Vec::new();
    };
    let Some(risks) = mark
        .get("risks")
        .and_then(|list| Vec::<Risk>::deserialize(list).ok())
    else {
        return Vec::new();
    };
    let stale = |repo: &str| {
        let shipped = record
            .get("repos")
            .and_then(|repos| repos.get(repo))
            .and_then(|claim| claim.get("pr"))
            .is_some_and(|pr| !pr.is_null());
        let marked = mark
            .get("heads")
            .and_then(|heads| heads.get(repo))
            .and_then(Value::as_str);
        shipped || marked.is_some_and(|sha| head_of(repo).is_some_and(|head| head.trim() != sha))
    };
    risks
        .into_iter()
        .filter(|risk| !stale(&risk.repo))
        .map(|risk| {
            let lines = risk.lines.filter(|_| !edited(&risk.repo, &risk.file));
            Risk { lines, ..risk }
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
                Severity::ChangeRequested => FindingSeverity::ChangeRequested,
                Severity::Nit => FindingSeverity::Nit,
                Severity::Future => FindingSeverity::Future,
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
pub async fn answer(
    handle: &DiffHandle,
    ws: &str,
    query: Option<&str>,
    rkyv: bool,
) -> Response<Body> {
    let (scope, at) = (scope_of(query), at_of(query));
    let (worker, name) = (handle.clone(), ws.to_owned());
    match tokio::task::spawn_blocking(move || {
        crate::meter::measure("view", "diff", || worker.view(&name, scope, at))
    })
    .await
    {
        Ok(Ok(view)) => respond(&view, rkyv),
        Ok(Err(error)) => reply(&Reply::json(404, &json!({ "error": error.to_string() }))),
        Err(_) => reply(&Reply::json(500, &json!({ "error": "diff read aborted" }))),
    }
}

#[must_use]
// rkyv has no unknown-field handling, so only this exact build gets it; the version gate compares version strings alone.
pub fn wants_rkyv(headers: &HeaderMap, stamp: Option<&str>) -> bool {
    let named = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());

    named(ACCEPT.as_str()) == Some(wire::RKYV)
        && stamp.is_some()
        && named(wire::RKYV_BUILD_HEADER) == stamp
}

fn respond(view: &DiffView, rkyv: bool) -> Response<Body> {
    let failed = |error: String| reply(&Reply::json(500, &json!({ "error": error })));
    if !rkyv {
        return serde_json::to_value(view).map_or_else(
            |error| failed(error.to_string()),
            |body| reply(&Reply::json(200, &body)),
        );
    }

    match wire::encode(view) {
        Ok(bytes) => Response::builder()
            .header(CONTENT_TYPE, wire::RKYV)
            .body(full(bytes))
            .unwrap_or_default(),
        Err(error) => failed(error.to_string()),
    }
}

/// Looks at the watched diffs every `POLL` and hands the key of each workspace that moved to `publish`. Never returns.
pub async fn watch(handle: DiffHandle, publish: impl Fn(&str) + Send + Sync + 'static) {
    let mut tick = tokio::time::interval(POLL);
    loop {
        tick.tick().await;
        let worker = handle.clone();
        let Ok(moved) = tokio::task::spawn_blocking(move || {
            crate::meter::tally("diff-watch", || worker.changed())
        })
        .await
        else {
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
    fn edits_are_the_signalled_files_inside_the_workspace_newest_first() {
        let signal = r#"{"seq":3,"recent":["/r/w/app/src/a.rs","/r/other/app/b.rs","/r/w/note","/r/w/lib/c.rs"]}"#;
        let file = |repo: &str, path: &str| EditedFile {
            repo: repo.to_owned(),
            path: path.to_owned(),
        };

        let outside_newest = r#"{"seq":4,"recent":["/tmp/x","/r/w/lib/c.rs"]}"#;

        assert_eq!(
            [signal, outside_newest, "["].map(|text| edits_in(text, Path::new("/r/w"))),
            [
                Some(Edits {
                    seq: 3,
                    latest: Some(file("app", "src/a.rs")),
                    recent: vec![file("app", "src/a.rs"), file("lib", "c.rs")],
                }),
                Some(Edits {
                    seq: 4,
                    latest: None,
                    recent: vec![file("lib", "c.rs")],
                }),
                None
            ]
        );
    }

    #[test]
    fn the_stamp_moves_with_the_edit_signal_the_held_findings_and_the_review_marks() {
        let root = tempfile::tempdir().expect("tempdir");
        let meta = crate::files::meta_dir(root.path());
        std::fs::create_dir_all(meta.join("diff-focus")).expect("focus dir");
        std::fs::create_dir_all(meta.join("review-held")).expect("held dir");
        std::fs::create_dir_all(meta.join("diff-panel")).expect("log dir");
        let write = |file: &str, text: &str| std::fs::write(meta.join(file), text).expect("write");
        let stamp = || watch_stamp(root.path(), "w");
        let none = stamp();
        write("diff-focus/w.json", r#"{"seq":1,"recent":[]}"#);
        let edited = stamp();
        write("diff-panel/w.edits.jsonl", "{}\n");
        let logged = stamp();
        write("review-held/w.json", "{}");
        let held = stamp();
        write("state.json", r#"{"workspaces":{"w":{"localReview":{}}}}"#);
        let marked = stamp();
        write(
            "state.json",
            r#"{"workspaces":{"w":{"localReview":{}},"v":{}}}"#,
        );
        let elsewhere = stamp();

        assert_eq!(
            [
                none == edited,
                edited == logged,
                logged == held,
                held == marked,
                marked == elsewhere
            ],
            [false, false, false, false, true]
        );
    }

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
                severity: FindingSeverity::Nit,
                keep: true,
                stale: true,
                summary: "s".to_owned(),
            }]
        );
    }

    #[test]
    fn risks_leave_with_a_moved_head_or_a_pr_and_lose_their_lines_in_an_edited_file() {
        let mark = |repo: &str, file: &str| json!({ "repo": repo, "file": file, "lines": [1, 4], "why": "w" });
        let record = json!({
            "repos": { "app": {}, "moved": {}, "shipped": { "pr": 7 } },
            "localReview": {
                "heads": { "app": "aaa", "moved": "aaa", "shipped": "aaa" },
                "risks": [
                    mark("app", "same.rs"),
                    mark("app", "edited.rs"),
                    mark("moved", "a.rs"),
                    mark("shipped", "a.rs"),
                ],
            },
        });

        let found = current_risks(
            &record,
            &|repo| Some(if repo == "moved" { "bbb\n" } else { "aaa\n" }.to_owned()),
            &|_, file| file == "edited.rs",
        );

        assert_eq!(
            found
                .iter()
                .map(|risk| (risk.file.as_str(), risk.lines))
                .collect::<Vec<_>>(),
            [("same.rs", Some((1, 4))), ("edited.rs", None)]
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
        let view = serde_json::to_value(view).expect("json");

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
    #[case::the_same_build(&[("accept", wire::RKYV), (wire::RKYV_BUILD_HEADER, "v1 7")], Some("v1 7"), true)]
    #[case::a_rebuild_of_the_same_version(&[("accept", wire::RKYV), (wire::RKYV_BUILD_HEADER, "v1 7")], Some("v1 8"), false)]
    #[case::a_daemon_without_a_build_time(&[("accept", wire::RKYV), (wire::RKYV_BUILD_HEADER, "v1 7")], None, false)]
    #[case::no_build_named(&[("accept", wire::RKYV)], None, false)]
    #[case::json_wanted(&[(wire::RKYV_BUILD_HEADER, "v1 7")], Some("v1 7"), false)]
    fn only_the_daemon_s_own_build_gets_rkyv(
        #[case] sent: &[(&str, &str)],
        #[case] own: Option<&str>,
        #[case] want: bool,
    ) {
        let mut headers = HeaderMap::new();
        for (name, value) in sent {
            headers.insert(
                hyper::header::HeaderName::from_bytes(name.as_bytes()).expect("name"),
                value.parse().expect("value"),
            );
        }

        assert_eq!(wants_rkyv(&headers, own), want);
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
        let list =
            json!({"reviews": {"at": 1, "rows": [{"repo": "o/r", "number": 3, "base": "feat/a"}]}});
        std::fs::write(meta.join("state.json"), state.to_string()).expect("state");
        std::fs::write(meta.join("prlist-state.json"), list.to_string()).expect("list");
        let lists = PrListStore::default();
        lists.open(&meta);

        let view = DiffHandle::new(root.path().to_path_buf())
            .with_lists(lists)
            .view("w", Scope::Branch, None)
            .expect("view");
        let diff: DiffView =
            serde_json::from_value(serde_json::to_value(view).expect("json")).expect("wire");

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
