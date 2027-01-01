use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ob_automation::{Note, Outcome};
use ob_gh::PrListKind;
use ob_proto::state::{State, Workspace};
use serde_json::Value;

use crate::files::meta_dir;
use crate::prlist_store::PrListStore;
use crate::watch_stacks::repo_slugs;

type Slugs = BTreeMap<String, Option<String>>;

const CHILD_LIMIT: Duration = Duration::from_mins(3);
const RETRY_AFTER: Duration = Duration::from_mins(10);

static TRIED: LazyLock<Mutex<Tried>> = LazyLock::new(Mutex::default);

#[derive(Debug, Default)]
pub(crate) struct Tried(HashMap<(&'static str, String, String), Instant>);

impl Tried {
    fn claim(&mut self, candidate: &Candidate, now: Instant) -> bool {
        self.0
            .retain(|_, at| now.saturating_duration_since(*at) < RETRY_AFTER);
        let key = (
            candidate.verb,
            candidate.reference.clone(),
            candidate.head.clone(),
        );

        match self.0.entry(key) {
            Entry::Vacant(slot) => {
                slot.insert(now);
                true
            }
            Entry::Occupied(_) => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    /// The `prs act` verb.
    pub verb: &'static str,
    pub reference: String,
    pub head: String,
    pub worktree: Option<PathBuf>,
}

fn text<'row>(row: &'row Value, key: &str) -> &'row str {
    row.get(key).and_then(Value::as_str).unwrap_or("")
}

fn on(row: &Value, key: &str) -> bool {
    row.get(key)
        .is_some_and(|value| value != &Value::Bool(false) && value != &Value::from(0))
}

fn ready(row: &Value) -> bool {
    let reviewing = row
        .get("bots")
        .and_then(Value::as_array)
        .is_some_and(|bots| {
            bots.iter()
                .any(|bot| matches!(text(bot, "state"), "reviewing" | "comments"))
        });

    text(row, "ci") == "success"
        && text(row, "mergeState") == "CLEAN"
        && !matches!(
            text(row, "decision"),
            "CHANGES_REQUESTED" | "REVIEW_REQUIRED"
        )
        && !reviewing
        && [
            "draft",
            "merged",
            "crossRepo",
            "queued",
            "autoMerge",
            "checksCut",
            "humanThreads",
            "botThreads",
        ]
        .iter()
        .all(|key| !on(row, key))
}

/// An armed PR that shows a blocker auto-merge may merge past. `prs act disarm` re-reads it live.
fn blocked(row: &Value) -> bool {
    on(row, "autoMerge")
        && !on(row, "merged")
        && !on(row, "queued")
        && (text(row, "ci") == "failure"
            || text(row, "mergeState") == "DIRTY"
            || text(row, "decision") == "CHANGES_REQUESTED"
            || on(row, "humanThreads")
            || on(row, "botThreads"))
}

/// Whether the PR's head branch has an undecided finding.
fn has_findings(root: &Path, row: &Value) -> bool {
    let slug = text(row, "repo");
    let registered: Vec<String> = ob_config::registry(root)
        .into_iter()
        .filter(|(_, known)| known.eq_ignore_ascii_case(slug))
        .map(|(name, _)| name)
        .collect();
    let names: Vec<&str> = registered
        .iter()
        .map(String::as_str)
        .chain(slug.rsplit('/').next())
        .collect();
    let number = row.get("number").and_then(Value::as_u64);

    // a damaged `state.json` cannot clear a PR, so it holds it
    ob_findings::undecided_anywhere(&meta_dir(root), &names, text(row, "branch"), number)
        .map_or_else(
            |fault| {
                tracing::warn!("{slug}: {fault}");
                true
            },
            |held| !held.is_empty(),
        )
}

/// What the watch may do by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct May {
    pub merge: bool,
    /// Turn auto-merge off on a blocked PR, from the next major release.
    pub disarm: bool,
}

/// A draft whose checks passed. `prs act ready-green` does not re-read the checks.
fn green_draft(row: &Value) -> bool {
    on(row, "draft")
        && text(row, "ci") == "success"
        && ["merged", "crossRepo", "queued", "checksCut"]
            .iter()
            .all(|key| !on(row, key))
}

/// A PR GitHub auto-merge could still wait on. `prs act arm` re-reads it live.
fn armable(row: &Value) -> bool {
    !matches!(
        text(row, "mergeState"),
        "CLEAN" | "HAS_HOOKS" | "UNSTABLE" | "DIRTY"
    ) && text(row, "decision") != "CHANGES_REQUESTED"
        && ["draft", "merged", "crossRepo", "queued", "autoMerge"]
            .iter()
            .all(|key| !on(row, key))
}

fn opens_on_green(root: &Path, ws: Option<&str>, slugs: &Slugs, row: &Value) -> bool {
    let folder = slugs.iter().find_map(|(folder, slug)| {
        slug.as_deref()
            .is_some_and(|known| known.eq_ignore_ascii_case(text(row, "repo")))
            .then_some(folder.as_str())
    });

    ob_config::pr_open(root, ws, folder, crate::providers::PROVIDERS.vocabulary())
        == ob_config::PrOpen::ReadyOnGreen
}

struct Owned {
    worktree: Option<PathBuf>,
}

fn skipped(name: &str, workspace: &Workspace) -> bool {
    name.starts_with('@')
        || workspace.review.is_some()
        || workspace.admin.is_some()
        || workspace.iceboxed.is_some()
}

/// The workspace and worktree folder that claim the row's branch.
fn holders<'a>(
    state: &'a State,
    slugs: &'a Slugs,
    row: &'a Value,
) -> impl Iterator<Item = (&'a str, &'a str, &'a Workspace)> {
    let (slug, branch) = (text(row, "repo"), text(row, "branch"));
    let number = row.get("number").and_then(Value::as_u64);
    let registered = move |folder: &str| {
        slugs
            .get(folder)
            .and_then(Option::as_deref)
            .is_some_and(|known| known.eq_ignore_ascii_case(slug))
    };

    state.workspaces.iter().flat_map(move |(name, workspace)| {
        workspace
            .repos
            .iter()
            .filter(move |(folder, claim)| {
                registered(folder)
                    && claim.branch.as_deref() == Some(branch)
                    && claim.pr.is_none_or(|pr| Some(pr) == number)
            })
            .map(move |(folder, _)| (name.as_str(), folder.as_str(), workspace))
    })
}

/// What the workspaces on the row's PR override `key` to; off wins when they differ.
fn overridden(state: &State, slugs: &Slugs, row: &Value, key: &str) -> Option<bool> {
    holders(state, slugs, row)
        .map(|(name, _, _)| name)
        .chain(watching(state, row))
        .filter_map(|name| state.workspaces.get(name)?.overrides.get(key)?.as_bool())
        .reduce(|held, next| held && next)
}

/// The workspace on the row's PR whose override says how it opens.
fn opener<'a>(state: &'a State, slugs: &'a Slugs, row: &'a Value) -> Option<&'a str> {
    holders(state, slugs, row)
        .map(|(name, _, _)| name)
        .chain(watching(state, row))
        .find(|name| {
            state
                .workspaces
                .get(*name)
                .is_some_and(|workspace| workspace.overrides.contains_key(ob_config::PR_OPEN))
        })
}

fn watching<'a>(state: &'a State, row: &'a Value) -> impl Iterator<Item = &'a str> {
    let number = row.get("number").and_then(Value::as_u64);

    state
        .watching
        .iter()
        .flatten()
        .filter(move |(_, entry)| {
            entry.slug.eq_ignore_ascii_case(text(row, "repo"))
                && Some(entry.pr) == number
                && entry.branch == text(row, "branch")
        })
        .map(|(_, entry)| entry.ws.as_str())
}

/// Whether only a review, admin or iceboxed workspace or an orchestration tab has the PR.
fn set_aside(state: &State, slugs: &Slugs, row: &Value) -> bool {
    let skips = |name: &str| {
        state
            .workspaces
            .get(name)
            .is_some_and(|workspace| skipped(name, workspace))
    };

    holders(state, slugs, row).any(|(name, _, workspace)| skipped(name, workspace))
        || watching(state, row).any(skips)
}

fn claimed(root: &Path, state: &State, slugs: &Slugs, row: &Value) -> Option<Owned> {
    row.get("number").and_then(Value::as_u64)?;
    let held = holders(state, slugs, row)
        .find(|(name, _, workspace)| !skipped(name, workspace))
        .map(|(name, folder, _)| root.join(name).join(folder));
    let watched = watching(state, row).any(|ws| {
        state
            .workspaces
            .get(ws)
            .is_none_or(|workspace| !skipped(ws, workspace))
    });

    (held.is_some() || watched).then_some(Owned { worktree: held })
}

#[must_use]
pub(crate) fn candidates(
    root: &Path,
    state: &State,
    slugs: &Slugs,
    rows: &[Value],
    may: May,
) -> Vec<Candidate> {
    let opted = ob_config::auto_merge_slugs(root, crate::providers::PROVIDERS.vocabulary());

    rows.iter()
        .filter(|row| !text(row, "head").is_empty())
        .filter_map(|row| {
            let flag = |key| overridden(state, slugs, row, key);
            let merges = flag(ob_config::AUTOMERGE).unwrap_or(may.merge) && ready(row);
            let slug = text(row, "repo").to_ascii_lowercase();
            let opts_in = flag(ob_config::AUTO_MERGE).unwrap_or_else(|| opted.contains(&slug));
            let arms = !merges && opts_in && armable(row);
            let armed = on(row, "autoMerge");
            // an override that turns auto-merge off also takes back what is already armed
            let disarms = armed
                && (flag(ob_config::AUTO_MERGE) == Some(false)
                    || may.disarm && (blocked(row) || has_findings(root, row)));
            if !merges && !arms && !disarms && !green_draft(row) {
                return None;
            }
            let owned = claimed(root, state, slugs, row);
            // every PR you authored in an opted-in repo is armed, claimed or not
            if arms && owned.is_none() && set_aside(state, slugs, row) {
                return None;
            }
            // turning auto-merge off is safe on a set-aside PR too
            let anyones = arms
                || (disarms
                    && (opted.contains(&text(row, "repo").to_ascii_lowercase())
                        || set_aside(state, slugs, row)));
            let worktree = match owned {
                Some(found) => found.worktree,
                None if anyones => None,
                None => return None,
            };
            let verb = match merges {
                _ if disarms => "disarm",
                true => "automerge",
                false if arms => "arm",
                false if opens_on_green(root, opener(state, slugs, row), slugs, row) => {
                    "ready-green"
                }
                false => return None,
            };

            Some(Candidate {
                verb,
                reference: format!("{}#{}", text(row, "repo"), row.get("number")?.as_u64()?),
                head: text(row, "head").to_owned(),
                worktree,
            })
        })
        .collect()
}

/// Whether the watch merges by itself, `None` when the watch is off or the config can't be read.
fn automerges(root: &Path) -> Option<bool> {
    let layers = ob_config::load_root_layers(
        &root.join(ob_config::ROOT_CONFIG_FILE),
        crate::providers::PROVIDERS.vocabulary(),
    )
    .ok()?;
    let config = layers.to_json();
    let off = |pointer| config.pointer(pointer) == Some(&Value::Bool(false));

    (!off("/watch/enabled")).then(|| !off("/watch/automerge"))
}

fn current(root: &Path, lists: &PrListStore) -> Vec<Candidate> {
    let Some(automerge) = automerges(root) else {
        return Vec::new();
    };
    let state = crate::state_read::typed(&meta_dir(root));
    let (Some(state), Ok(slugs)) = (state, repo_slugs(root)) else {
        return Vec::new();
    };

    candidates(
        root,
        &state,
        &slugs,
        &lists.rows(PrListKind::Prs),
        May {
            merge: automerge,
            disarm: ob_proc::next_major(),
        },
    )
}

fn due(root: &Path, lists: &PrListStore) -> Vec<Candidate> {
    let found = current(root, lists);
    let mut tried = TRIED.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();

    found
        .into_iter()
        .filter(|candidate| tried.claim(candidate, now))
        .collect()
}

fn pass_of(verb: &str) -> &'static str {
    match verb {
        "automerge" => "prs act automerge",
        "arm" => "prs act arm",
        "disarm" => "prs act disarm",
        _ => "prs act ready-green",
    }
}

async fn merge(program: &OsStr, root: &Path, candidate: &Candidate) {
    ob_meter::count_spawn(program, ["prs"]);
    let mut cmd = tokio::process::Command::new(program);

    cmd.args(["prs", "act", candidate.verb, &candidate.reference, "--head"])
        .arg(&candidate.head)
        .env("OVERBRIDGE_ROOT", root)
        .env("OVERBRIDGE_CALLER", "daemon")
        .env_remove("OVERBRIDGE_NAME")
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if let Some(dir) = &candidate.worktree {
        cmd.arg("--worktree").arg(dir);
    }
    let started = Instant::now();
    let (merged, said) =
        match tokio::time::timeout(CHILD_LIMIT, crate::meter::ask(&mut cmd).output()).await {
            Ok(Ok(mut out)) => {
                crate::meter::child(pass_of(candidate.verb), started, &mut out.stderr);
                let said = String::from_utf8_lossy(&out.stderr).trim().to_owned();

                (out.status.success(), said)
            }
            Ok(Err(err)) => (false, format!("could not start: {err}")),
            Err(_late) => (false, "timed out".to_owned()),
        };
    tracing::info!("{} {}: {said}", candidate.verb, candidate.reference);
    let (root, candidate) = (root.to_owned(), candidate.clone());

    // the log takes a file lock
    tokio::task::spawn_blocking(move || record(&root, &candidate, merged, &said))
        .await
        .unwrap_or_default();
}

/// One log entry for an attempt. A refusal repeats on every retry, so it collapses like a no-op scan.
fn record(root: &Path, candidate: &Candidate, merged: bool, said: &str) {
    let line = said.lines().next_back().unwrap_or_default();
    let why = line.strip_prefix("overbridge: ").unwrap_or(line);
    let outcome = match merged {
        true => Outcome::Done,
        false if why.contains(": held: ") => Outcome::NoOp,
        false => Outcome::Failed,
    };
    let folder = |path: &Path| path.file_name()?.to_str().map(str::to_owned);
    let repo = candidate.worktree.as_deref().and_then(folder);
    let ws = candidate
        .worktree
        .as_deref()
        .and_then(Path::parent)
        .and_then(folder);
    let names = match candidate.verb {
        "automerge" => ("merge", "merge"),
        "arm" => ("merge", "auto-merge"),
        "disarm" => ("merge", "auto-merge off"),
        _ => ("ready", "ready"),
    };
    let note = Note::new(names, outcome, why).target(&candidate.reference);
    let note = ws.as_deref().map_or(note, |name| note.ws(name));
    let note = repo.as_deref().map_or(note, |name| note.repo(name));

    ob_automation::root_log(root, &meta_dir(root)).note(&note);
}

async fn off_thread(
    root: &Path,
    lists: &PrListStore,
    read: fn(&Path, &PrListStore) -> Vec<Candidate>,
) -> Vec<Candidate> {
    let (root, lists) = (root.to_path_buf(), lists.clone());

    tokio::task::spawn_blocking(move || read(&root, &lists))
        .await
        .unwrap_or_default()
}

pub(crate) fn kick(root: PathBuf, lists: PrListStore) {
    tokio::spawn(async move {
        let program = crate::export_run::ob_program();

        for candidate in off_thread(&root, &lists, due).await {
            if off_thread(&root, &lists, current)
                .await
                .contains(&candidate)
            {
                merge(&program, &root, &candidate).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use ob_automation::Query;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn state() -> State {
        serde_json::from_value(json!({
            "version": 1,
            "workspaces": { "w1": { "repos": { "app": { "branch": "feat/a" } } } }
        }))
        .expect("state")
    }

    fn merging(merge: bool) -> May {
        May {
            merge,
            disarm: false,
        }
    }

    fn slugs() -> Slugs {
        Slugs::from([("app".to_owned(), Some("me/app".to_owned()))])
    }

    fn row(key: &str, value: Value) -> Value {
        let mut row = json!({
            "repo": "me/app", "number": 1, "branch": "feat/a", "head": "abc",
            "draft": false, "ci": "success", "decision": "", "mergeState": "CLEAN",
            "bots": [{ "state": "none" }]
        });
        row[key] = value;
        row
    }

    #[rstest]
    #[case::green("ci", json!("success"), 1)]
    #[case::pending("ci", json!("pending"), 0)]
    #[case::no_checks("ci", json!("none"), 0)]
    #[case::behind("mergeState", json!("BEHIND"), 0)]
    #[case::draft("draft", json!(true), 0)]
    #[case::bot_still_reviewing("bots", json!([{ "state": "reviewing" }]), 0)]
    #[case::bot_rate_limited("bots", json!([{ "state": "limited" }]), 1)]
    #[case::open_thread("botThreads", json!(1), 0)]
    #[case::changes_requested("decision", json!("CHANGES_REQUESTED"), 0)]
    #[case::unclaimed("branch", json!("feat/other"), 0)]
    fn picks_only_a_claimed_green_pr(#[case] key: &str, #[case] value: Value, #[case] want: usize) {
        let found = candidates(
            Path::new("/ws"),
            &state(),
            &slugs(),
            &[row(key, value)],
            merging(true),
        );

        assert_eq!(found.len(), want);
    }

    #[test]
    fn an_auto_merge_override_turned_off_disarms_what_is_armed() {
        let state: State = serde_json::from_value(json!({
            "version": 1,
            "workspaces": { "w1": {
                "repos": { "app": { "branch": "feat/a" } },
                "overrides": { "agent.auto-merge": false }
            } }
        }))
        .expect("state");

        let found = candidates(
            Path::new("/ws"),
            &state,
            &slugs(),
            &[row("autoMerge", json!(true))],
            merging(false),
        );
        let verbs: Vec<&str> = found.iter().map(|candidate| candidate.verb).collect();

        assert_eq!(verbs, ["disarm"]);
    }

    #[test]
    fn a_watched_pr_is_still_picked_once_its_workspace_is_gone() {
        let state: State = serde_json::from_value(json!({
            "version": 1,
            "workspaces": {},
            "watching": { "me/app#1": {
                "repo": "app", "slug": "me/app", "branch": "feat/a", "pr": 1, "ws": "w1",
                "since": "2026-01-01T00:00:00Z", "noticedAt": "2026-01-01T00:00:00Z"
            } }
        }))
        .expect("state");

        let found = candidates(
            Path::new("/ws"),
            &state,
            &slugs(),
            &[row("ci", json!("success"))],
            merging(true),
        );

        assert_eq!(
            found,
            vec![Candidate {
                verb: "automerge",
                reference: "me/app#1".to_owned(),
                head: "abc".to_owned(),
                worktree: None,
            }]
        );
    }

    #[rstest]
    #[case::ready_on_green("ready-on-green", "success", &["ready-green"])]
    #[case::still_running("ready-on-green", "pending", &[])]
    #[case::no_checks("ready-on-green", "none", &[])]
    #[case::kept_draft("draft", "success", &[])]
    #[case::opens_ready("ready", "success", &[])]
    fn a_green_draft_is_readied_only_under_ready_on_green(
        #[case] mode: &str,
        #[case] ci: &str,
        #[case] want: &[&str],
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let yaml = format!("defaults:\n  agent:\n    pr-open: {mode}\n");
        std::fs::write(dir.path().join(ob_config::ROOT_CONFIG_FILE), yaml).expect("config");
        let mut draft = row("draft", json!(true));
        draft["ci"] = json!(ci);
        draft["mergeState"] = json!("DRAFT");

        let found = candidates(dir.path(), &state(), &slugs(), &[draft], merging(false));
        let verbs: Vec<&str> = found.iter().map(|candidate| candidate.verb).collect();

        assert_eq!(verbs, want);
    }

    #[test]
    fn a_watched_draft_is_not_readied_when_its_workspace_overrides_to_draft() {
        let dir = tempfile::tempdir().expect("tempdir");
        let yaml = "defaults:\n  agent:\n    pr-open: ready-on-green\n";
        std::fs::write(dir.path().join(ob_config::ROOT_CONFIG_FILE), yaml).expect("config");
        let written = json!({
            "version": 1,
            "workspaces": { "w1": { "repos": {}, "overrides": { "agent.pr-open": "draft" } } },
            "watching": { "me/app#1": {
                "repo": "app", "slug": "me/app", "branch": "feat/a", "pr": 1, "ws": "w1",
                "since": "2026-01-01T00:00:00Z", "noticedAt": "2026-01-01T00:00:00Z"
            } }
        });
        std::fs::create_dir_all(dir.path().join(".overbridge")).expect("meta");
        std::fs::write(
            dir.path().join(".overbridge/state.json"),
            written.to_string(),
        )
        .expect("state");
        let state: State = serde_json::from_value(written).expect("state");
        let mut draft = row("draft", json!(true));
        draft["mergeState"] = json!("DRAFT");

        let found = candidates(dir.path(), &state, &slugs(), &[draft], merging(false));

        assert_eq!(found, vec![]);
    }

    #[rstest]
    #[case::iceboxed(json!({ "iceboxed": { "since": "2026-01-01T00:00:00Z" }, "repos": { "app": { "branch": "feat/a" } } }), "me/app")]
    #[case::another_owners_repo(json!({ "repos": { "app": { "branch": "feat/a" } } }), "them/app")]
    fn leaves_a_pr_alone(#[case] workspace: Value, #[case] slug: &str) {
        let state: State =
            serde_json::from_value(json!({ "version": 1, "workspaces": { "w1": workspace } }))
                .expect("state");

        let found = candidates(
            Path::new("/ws"),
            &state,
            &slugs(),
            &[row("repo", json!(slug))],
            merging(true),
        );

        assert_eq!(found, Vec::new());
    }

    #[rstest]
    #[case::blocked("mergeState", json!("BLOCKED"), &["arm"])]
    #[case::clean_is_never_armed("mergeState", json!("CLEAN"), &[])]
    #[case::unstable_is_refused_by_github("mergeState", json!("UNSTABLE"), &[])]
    #[case::draft("draft", json!(true), &[])]
    #[case::already_on("autoMerge", json!(true), &[])]
    #[case::unclaimed("branch", json!("feat/other"), &["arm"])]
    #[case::iceboxed("branch", json!("feat/iced"), &[])]
    #[case::repo_off("repo", json!("me/other"), &[])]
    fn arms_every_pr_of_an_opted_in_repo(
        #[case] key: &str,
        #[case] value: Value,
        #[case] want: &[&str],
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let repos = "[repos.app]\nurl = \"git@github.com:me/app.git\"\n";
        std::fs::write(dir.path().join("repos.toml"), repos).expect("repos");
        let yaml = "repos:\n  app:\n    agent:\n      auto-merge: true\n";
        std::fs::write(dir.path().join(ob_config::ROOT_CONFIG_FILE), yaml).expect("config");
        let state: State = serde_json::from_value(json!({ "version": 1, "workspaces": {
            "w1": { "iceboxed": { "since": "2026-01-01T00:00:00Z" }, "repos": { "app": { "branch": "feat/iced" } } }
        } }))
        .expect("state");
        let mut open = row("ci", json!("pending"));
        open["mergeState"] = json!("BLOCKED");
        open[key] = value;

        let found = candidates(dir.path(), &state, &slugs(), &[open], merging(false));
        let verbs: Vec<&str> = found.iter().map(|candidate| candidate.verb).collect();

        assert_eq!(verbs, want);
    }

    #[rstest]
    #[case::failing("ci", json!("failure"), true, &["disarm"])]
    #[case::conflicting("mergeState", json!("DIRTY"), true, &["disarm"])]
    #[case::changes_requested("decision", json!("CHANGES_REQUESTED"), true, &["disarm"])]
    #[case::open_thread("humanThreads", json!(1), true, &["disarm"])]
    #[case::pending("ci", json!("pending"), true, &[])]
    #[case::queued("queued", json!(true), true, &[])]
    #[case::unclaimed("branch", json!("feat/other"), true, &[])]
    #[case::stable("ci", json!("failure"), false, &[])]
    fn an_armed_pr_that_shows_a_blocker_is_disarmed(
        #[case] key: &str,
        #[case] value: Value,
        #[case] disarm: bool,
        #[case] want: &[&str],
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut open = row("autoMerge", json!(true));
        open["ci"] = json!("failure");
        if key != "ci" && key != "branch" {
            open["ci"] = json!("pending");
        }
        open[key] = value;
        let may = May {
            merge: true,
            disarm,
        };

        let found = candidates(dir.path(), &state(), &slugs(), &[open], may);
        let verbs: Vec<&str> = found.iter().map(|candidate| candidate.verb).collect();

        assert_eq!(verbs, want);
    }

    #[rstest]
    #[case::unset("", true)]
    #[case::automerge_off("watch:\n  automerge: false\n", false)]
    #[case::watch_off("watch:\n  enabled: false\n", false)]
    fn the_root_config_turns_it_off(#[case] yaml: &str, #[case] want: bool) {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join(ob_config::ROOT_CONFIG_FILE), yaml).expect("config");

        assert_eq!(automerges(dir.path()) == Some(true), want);
    }

    #[rstest]
    #[case::merged(true, "merged PR #1", Outcome::Done, "merged PR #1")]
    #[case::refused(
        false,
        "overbridge: PR #1: held: a draft",
        Outcome::NoOp,
        "PR #1: held: a draft"
    )]
    #[case::failed(
        false,
        "overbridge: PR #1: conflict",
        Outcome::Failed,
        "PR #1: conflict"
    )]
    fn an_attempt_is_logged_with_why(
        #[case] merged: bool,
        #[case] said: &str,
        #[case] outcome: Outcome,
        #[case] why: &str,
    ) {
        let root = tempfile::tempdir().expect("tempdir");
        let candidate = Candidate {
            verb: "automerge",
            reference: "me/app#1".to_owned(),
            head: "abc".to_owned(),
            worktree: Some(root.path().join("w1").join("app")),
        };

        record(root.path(), &candidate, merged, said);
        let entries = ob_automation::root_log(root.path(), &meta_dir(root.path()))
            .page(&Query::default())
            .entries;
        let found: Vec<_> = entries
            .iter()
            .map(|entry| {
                (
                    entry.outcome,
                    entry.reason.as_str(),
                    entry.workspace.as_deref(),
                )
            })
            .collect();

        assert_eq!(found, vec![(outcome, why, Some("w1"))]);
    }

    #[test]
    fn a_head_is_tried_once_until_the_retry_time() {
        let candidate = Candidate {
            verb: "automerge",
            reference: "me/app#1".to_owned(),
            head: "abc".to_owned(),
            worktree: None,
        };
        let (mut tried, start) = (Tried::default(), Instant::now());

        assert!(tried.claim(&candidate, start));
        assert!(!tried.claim(&candidate, start + Duration::from_secs(599)));
        assert!(tried.claim(&candidate, start + RETRY_AFTER + Duration::from_secs(1)));
    }
}
