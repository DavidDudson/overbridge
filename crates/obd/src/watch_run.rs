//! The real watch tick: reads and effects behind `WatchPort` for the daemon, and the beat that
//! decides when one runs (`claim_watch`, then the single-flight on `State.watchPid`).
//!
//! Every effect that opens a tab, types or removes goes through the hidden `overbridge watch effect
//! <kind>`, which prints JSON. One snapshot per tick, one process per effect, each with a time
//! limit.

use crate::live::MachineStore;
use crate::prlist_store::PrListStore;
use ob_machine::pass;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_automation::{Log, Note};
use ob_fs::{LockPolicy, SystemPace, UpdateError, read_json, update_json};
use ob_gh::{MAX_PAGE_SIZE, PrListKind, bundle_file, context_dir, read_stored};
use ob_proto::agent::AgentState;
use ob_proto::state::{State, WatchEntry, Workspace};
use ob_time::parse_utc;
use ob_watch::{
    Cause, MainBreak, MainRead, NudgeLabel, PrFacts, WATCH_STARTUP_MS, WATCH_TICK_MS, WatchConfig,
    claim_watch, read_main_red, release_watch, take_single_flight,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tracing::Level;

use crate::handler::Core;
use crate::top_store::TopStore;
use crate::wake_live;
use crate::wake_run::Refusal;
use crate::watch_facts::{agent_facts, claimed_cache, pending_wakes};
use crate::watch_host::{Heads, SystemGit, agent_up, claims_from_state, git_clean};
use crate::watch_nudge::StackLayer;
use crate::watch_stacks::{holder, repo_slugs, stack_facts};
use crate::watch_tick::{
    AgentInfo, HeldContext, WATCH_ROWS_MAX_AGE_MS, WatchActs, WatchAgents, WatchGit, WatchJournal,
    WatchPrs, WatchReport, WatchRepos, WatchRows, WatchStore, WsCache, watch_tick,
};
use ob_fs::liveness::pid_alive;
use ob_machine::reclaim_run::iso;
use ob_stacks::Layer;
use ob_ws::open_proposals;

/// How long the snapshot, a read or a one-line effect may run.
const READ_MS: u64 = 60_000;
/// A delivery may recreate a workspace (fetch, checkout, scaffold).
const DELIVER_MS: u64 = 300_000;
const CONFLICT_GIT_TIMEOUT: Duration = Duration::from_secs(15);
/// The pre and post ticks run the local review, the check wake, the blockers and the review environments.
const EXTRA_MS: u64 = 300_000;
/// The read of the default branches' checks.
const MAIN_RED_MS: u64 = 30_000;
const GIT_MS: u64 = 10_000;
/// How long a removal mark hides the workspace before its worker has written its pid.
const REMOVING_GRACE_MS: u64 = 30_000;

pub(crate) fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |data| {
            u64::try_from(data.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Run `argv` for at most `ms`, with `input` on stdin; what it printed when it exited 0.
fn exec(rt: &Handle, argv: &[String], input: &str, ms: u64) -> Result<String, String> {
    let (program, rest) = argv.split_first().ok_or("no command")?;
    rt.block_on(async {
        let started = std::time::Instant::now();
        let mut cmd = tokio::process::Command::new(program);
        let mut child = crate::meter::ask(&mut cmd)
            .args(rest)
            .env("OVERBRIDGE_CALLER", "daemon")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|err| format!("could not start {program}: {err}"))?;
        let stdin = child.stdin.take();
        let run = async {
            if let Some(mut stdin) = stdin {
                use tokio::io::AsyncWriteExt as _;
                // a child that exits before reading closes the pipe: its exit status says why
                let _written = stdin.write_all(input.as_bytes()).await;
            }
            child.wait_with_output().await
        };
        let mut out = tokio::time::timeout(Duration::from_millis(ms), run)
            .await
            .ok()
            .ok_or_else(|| format!("{program} took longer than {}s", ms / 1000))?
            .map_err(|err| err.to_string())?;
        crate::meter::child(&child_name(rest), started, &mut out.stderr);
        ob_meter::gh::spawned(
            program,
            rest,
            out.status.success(),
            &String::from_utf8_lossy(&out.stderr),
        );
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(format!(
                "{program} exited with {}{}",
                out.status,
                crate::job_record::last_line(&out.stderr)
            ))
        }
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AgentFacts {
    state: Option<String>,
    at_ms: Option<u64>,
    turn_start_ms: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct CacheFacts {
    prs_open: Option<bool>,
    merged: Option<serde_json::Map<String, Value>>,
    title: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct WsFacts {
    agent: AgentFacts,
    cache: CacheFacts,
    has_agent_pane: bool,
    waits_on_checks: bool,
    proposals: u64,
}

#[derive(Debug, Default, Deserialize)]
struct LocalLayer {
    branch: String,
    pr: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct StackFacts {
    display: Vec<Vec<String>>,
    local: Vec<Vec<LocalLayer>>,
}

/// The facts snapshot of one tick.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Facts {
    watch: Value,
    github_orgs: Vec<String>,
    reviews_on: bool,
    focused: Option<String>,
    workspaces: BTreeMap<String, WsFacts>,
    repos: BTreeMap<String, Option<String>>,
    stacks: BTreeMap<String, StackFacts>,
}

fn reviews_on(cfg: &Value) -> bool {
    cfg.pointer("/reviewEnv/enabled") == Some(&Value::Bool(true))
}

/// The one snapshot a tick reads, as the JSON `Facts` deserializes. An unreadable root config or
/// repo list, or a cache that needs a workspace state lacks, is an error, so the beat fails.
fn read_facts(meta: &Path, tops: &TopStore) -> Result<Value, String> {
    let root = meta.parent().ok_or("the meta dir has no parent")?;
    let file = root.join(ob_config::ROOT_CONFIG_FILE);
    let layers = ob_config::load_root_layers(&file, crate::providers::PROVIDERS.vocabulary())
        .map_err(|err| format!("{}: {err}", file.display()))?;
    let cfg = layers.to_json();
    let state: State = read_json(&meta.join("state.json"))
        .map_err(|err| format!("state.json: {err}"))?
        .unwrap_or_else(State::default);
    let wakes_on = cfg.pointer("/checkWake/enabled") == Some(&Value::Bool(true));
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |data| data.as_secs_f64() * 1000.0);
    let alive = |pid: u32| pid_alive(pid);
    let mut workspaces = serde_json::Map::new();
    for ws in state.workspaces.keys() {
        let cache = claimed_cache(tops, &state, ws)?;
        workspaces.insert(
            ws.clone(),
            json!({
                "agent": agent_facts(meta, ws, now, &alive),
                "cache": cache,
                "hasAgentPane": agent_up(meta, ws, &alive),
                "waitsOnChecks": wakes_on && pending_wakes(meta, ws) > 0,
                "proposals": open_proposals(meta, ws),
            }),
        );
    }
    let claimed: BTreeSet<&str> = state
        .workspaces
        .values()
        .flat_map(|writer| writer.repos.keys().map(String::as_str))
        .collect();
    Ok(json!({
        "watch": cfg.get("watch").cloned().unwrap_or(Value::Null),
        "githubOrgs": cfg.get("githubOrgs").cloned().unwrap_or_else(|| json!([])),
        "reviewsOn": reviews_on(cfg),
        "wakesOn": wakes_on,
        "focused": ob_fs::gui_focus::shown(meta).flatten(),
        "workspaces": workspaces,
        "repos": repo_slugs(root)?,
        "stacks": stack_facts(root, claimed),
    }))
}

/// What the daemon needs to run the watch.
#[derive(Debug, Clone)]
pub(crate) struct WatchRunner {
    /// The meta dir.
    pub meta: PathBuf,
    /// The daemon's pid, the single-flight owner.
    pub pid: u32,
    /// The command that starts `overbridge`.
    pub shim: Vec<String>,
    pub machine: Arc<MachineStore>,
    pub lists: PrListStore,
    pub tops: TopStore,
    /// Where the shared GitHub client is found once it is installed.
    pub core: Option<Arc<Core>>,
    /// When each base branch was last fetched for a conflict test.
    pub fetched: Arc<crate::watch_conflicts::Fetched>,
}

struct Port<'a> {
    run: &'a WatchRunner,
    rt: &'a Handle,
    facts: Facts,
    woken: BTreeSet<String>,
    journal: Log,
    heads: Heads,
    /// The last state that could be read.
    held: RefCell<State>,
}

impl Port<'_> {
    fn graphql(&self, query: &str) -> String {
        if let Some(gh) = self.run.core.as_deref().and_then(Core::gh) {
            let read = tokio::time::timeout(
                Duration::from_millis(MAIN_RED_MS),
                gh.raw(query.to_owned(), false),
            );
            return self.rt.block_on(read).unwrap_or_default();
        }
        // no token in this daemon yet: gh reads with its own
        let argv = ["gh", "api", "graphql", "-f", &format!("query={query}")].map(str::to_owned);
        // gh exits 1 when one repo errors yet still prints the others
        exec_any(self.rt, &argv, MAIN_RED_MS)
    }

    // Unchecked git spawn: git goes through `exec_any`: time-limited by GIT_MS, not counted
    /// The `needs` edges of a default branch's checks, from the bare clone; its own branch when the head is not fetched.
    fn main_needs(&self, root: &Path, slug: &str, read: &MainRead) -> Vec<Vec<String>> {
        let Some(bare) = crate::context_run::bare_of(root, slug) else {
            return Vec::new();
        };
        let dir = format!("--git-dir={}", bare.display());
        let git = |args: &[&str]| {
            let argv: Vec<String> = ["git", dir.as_str()]
                .iter()
                .chain(args)
                .map(|&word| word.to_owned())
                .collect();

            Some(exec_any(self.rt, &argv, GIT_MS)).filter(|out| !out.is_empty())
        };
        let remote = format!("refs/remotes/origin/{}", read.branch);
        let revs: Vec<&str> = read
            .head
            .iter()
            .map(String::as_str)
            .chain([remote.as_str()])
            .collect();
        let checks: Vec<(&str, &str)> = read
            .checks
            .iter()
            .map(|check| {
                (
                    check.workflow.as_deref().unwrap_or_default(),
                    check.name.as_str(),
                )
            })
            .collect();

        ob_refresh::needs_at(git, &revs, &checks)
    }

    fn deliver_comments(&self) {
        let Some(read) = self.rows() else {
            return;
        };
        let delivered = crate::pr_comments::run(
            &self.run.meta,
            epoch_ms(),
            &self.state(),
            (&read.rows, read.complete),
            |query| self.graphql(query),
        );

        for done in delivered {
            let what = ("watch", "comments");
            let note = match done.sent {
                Some(0) => Note::idle(what, "no new comment"),
                Some(_) => Note::done(what, "new comments put in the inbox"),
                None => Note::idle(what, "the comments could not be delivered; asking again"),
            };
            self.record(&note.ws(&done.target.ws).target(&done.target.key));
        }
    }

    fn refresh_main_ci(&self) {
        let Some((root, slugs)) = self
            .run
            .meta
            .parent()
            .and_then(|root| Some((root, repo_slugs(root).ok()?)))
        else {
            return;
        };

        let released =
            crate::unreleased::refresh(root, &self.run.meta, epoch_ms(), &slugs, |query| {
                self.graphql(query)
            });
        if let Some(answered) = released {
            let why = if answered {
                "read what each repo has not released"
            } else {
                "the release read failed, so it shows as not known"
            };
            self.record(&Note::idle(("watch", "unreleased"), why));
        }

        let read = crate::main_ci::refresh(
            &self.run.meta,
            epoch_ms(),
            &self.state(),
            &slugs,
            (
                |query: &str| self.graphql(query),
                |slug: &str, read: &MainRead| self.main_needs(root, slug, read),
            ),
        );
        if let Some(read) = read {
            let why = if read {
                "read default-branch CI"
            } else {
                "the read failed, so the last rows stay"
            };
            self.record(&Note::idle(("watch", "main-ci"), why));
        }
    }

    fn record_ci_jobs(&self) {
        // only through the daemon's client: REST with ETags, inside the shared rate gate
        let Some(gh) = self.run.core.as_deref().and_then(Core::rest) else {
            return;
        };
        let Some(root) = self.run.meta.parent() else {
            return;
        };
        let Ok(slugs) = repo_slugs(root) else {
            return;
        };
        let read = crate::ci_jobs::refresh(
            &self.run.meta,
            epoch_ms(),
            &crate::ci_jobs::Claims {
                state: &self.state(),
                slugs: &slugs,
                layers: |repo: &str, branch: &str| ob_stacks::stack_branches(root, repo, branch),
            },
            |path, etag| {
                let headers: Vec<(&str, &str)> =
                    etag.iter().map(|etag| ("if-none-match", *etag)).collect();
                let call = tokio::time::timeout(
                    Duration::from_millis(MAIN_RED_MS),
                    gh.rest_get(path, &headers, false),
                );
                let reply = self.rt.block_on(call).ok()?.ok()?;
                let etag = reply
                    .headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("etag"))
                    .map(|(_, value)| value.clone());

                // a rate limit is an error above; any other status is the branch's answer
                Some(crate::ci_jobs::Answer {
                    status: reply.status,
                    etag,
                    body: reply.body,
                })
            },
        );

        if let Some(read) = read {
            let why = if read {
                "recorded the CI jobs of owned branches"
            } else {
                "a read failed, so the rest waits for the next pass"
            };
            self.record(&Note::idle(("watch", "ci-jobs"), why));
        }
    }

    fn refresh_releases(&self) {
        // only through the daemon's client: this runs above the gates, where a `gh` spawn would reach tests
        if self.run.core.as_deref().and_then(Core::gh).is_none() {
            return;
        }
        let read =
            crate::releases::refresh(&self.run.meta, epoch_ms(), |query| self.graphql(query));

        if let Some(read) = read {
            let why = if read {
                "read the releases"
            } else {
                "the read failed, so the last releases stay"
            };
            self.record(&Note::idle(("watch", "releases"), why));
        }
    }

    /// Run an effect whose failure only costs this beat that extra: it is logged and the tick goes on.
    fn soft(&self, kind: &'static str, what: &str) {
        if let Err(err) = self.effect(kind, &json!({}), EXTRA_MS) {
            tracing::warn!(error = %err, "watch: {what} failed");
            let why = format!("failed: {err}");
            self.record(&Note::idle(("watch", kind), &why));
        }
    }

    fn effect(&self, kind: &str, input: &Value, ms: u64) -> Result<Value, pass::Failure> {
        let mut argv = self.run.shim.clone();
        argv.extend(["watch".into(), "effect".into(), kind.into()]);
        let out = exec(self.rt, &argv, &input.to_string(), ms)?;
        let reply: Value = serde_json::from_str(out.trim())
            .map_err(|err| format!("watch effect {kind}: {err}"))?;
        if reply.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(reply.get("value").cloned().unwrap_or(Value::Null))
        } else {
            Err(reply
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("failed")
                .into())
        }
    }

    fn state_file(&self) -> PathBuf {
        self.run.meta.join("state.json")
    }

    fn ws(&self, ws: &str) -> Option<&WsFacts> {
        self.facts.workspaces.get(ws)
    }
}

impl WatchStore for Port<'_> {
    fn config(&self) -> WatchConfig {
        WatchConfig::from_json(&self.facts.watch)
    }
    fn state(&self) -> State {
        // damage read as an empty state would drop every ledger entry kept for a workspace
        if let Some(read) = crate::state_read::known(&self.run.meta) {
            self.held.replace(read);
        }
        self.held.borrow().clone()
    }
    fn update(&mut self, change: &mut dyn FnMut(&mut State)) {
        let done = update_json(
            &self.state_file(),
            (&self.run.meta.join("state.lock"), LockPolicy::default()),
            &SystemPace,
            State::default,
            |text_s: &mut State| {
                change(text_s);
                Ok::<(), std::convert::Infallible>(())
            },
        );
        if let Err(err) = done {
            tracing::warn!(error = ?err, "watch: could not update state.json");
        }
    }
    fn now(&self) -> u64 {
        epoch_ms()
    }
    fn log(&self, level: Level, line: &str) {
        if level == Level::WARN {
            tracing::warn!("watch: {line}");
        } else {
            tracing::info!("watch: {line}");
        }
    }
}

impl WatchJournal for Port<'_> {
    fn record(&self, note: &Note<'_>) {
        self.journal.note(note);
    }
}

impl WatchPrs for Port<'_> {
    fn rows(&self) -> Option<WatchRows> {
        let list = self.run.lists.get(PrListKind::Prs)?;
        let age = epoch_ms().saturating_sub(list.at);
        if list.error.is_some() || list.at == 0 || age > WATCH_ROWS_MAX_AGE_MS {
            return None;
        }
        // recent merges ride in the same cache for the panel; to the watch a merged PR is one that left the list
        let open: Vec<PrFacts> = list
            .rows
            .into_iter()
            .filter_map(|row| serde_json::from_value::<PrFacts>(row).ok())
            .filter(|row| !row.merged)
            .collect();
        Some(WatchRows {
            complete: open.len() < MAX_PAGE_SIZE,
            rows: open,
            owners: self
                .facts
                .github_orgs
                .iter()
                .map(|opts| opts.to_lowercase())
                .collect(),
        })
    }
    fn context(&self, slug: &str, pr: u64) -> Option<HeldContext> {
        let bundle = read_stored(&self.run.meta, slug, pr)?;
        let file = context_dir(&self.run.meta).join(bundle_file(slug, pr));
        Some(HeldContext {
            bundle,
            file: file.to_string_lossy().into_owned(),
        })
    }
    fn main_red(&self, slugs: &[String]) -> BTreeMap<String, MainBreak> {
        read_main_red(crate::providers::BOTS, slugs, |query| self.graphql(query))
    }
    fn cache(&self, ws: &str) -> WsCache {
        self.ws(ws).map_or_else(WsCache::default, |writer| WsCache {
            prs_open: writer.cache.prs_open,
            merged: writer.cache.merged.is_some(),
            title: writer.cache.title.clone(),
        })
    }
    fn open_proposals(&self, ws: &str) -> u64 {
        self.ws(ws).map_or(0, |writer| writer.proposals)
    }
}

impl WatchGit for Port<'_> {
    fn conflict_files(&self, repo: &str, base: Option<&str>, head: &str) -> Option<Vec<String>> {
        let root = self.run.meta.parent()?;
        let clone = root.join(".bare").join(format!("{repo}.git"));
        // the tick waits on this, so a slow remote gets less time than other git calls
        let git = |dir: &Path, args: &[&str]| {
            ob_git::run_git(Some(dir), args, CONFLICT_GIT_TIMEOUT)
                .map_or((false, String::new()), |output| (output.ok, output.stdout))
        };
        let base = base.map(str::to_owned).or_else(|| {
            let (ok, out) = git(&clone, &["symbolic-ref", "--short", "HEAD"]);
            ok.then(|| out.trim().to_owned())
        })?;

        crate::watch_conflicts::conflicting(
            &git,
            &self.run.fetched,
            (&clone, &base, head),
            epoch_ms(),
        )
    }
}

impl WatchAgents for Port<'_> {
    fn agent(&self, ws: &str) -> AgentInfo {
        let arg = self.ws(ws).map(|writer| &writer.agent);
        AgentInfo {
            state: arg.and_then(|arg| arg.state.clone()).and_then(|text_s| {
                serde_json::from_value::<AgentState>(Value::String(text_s)).ok()
            }),
            at_ms: arg.and_then(|arg| arg.at_ms),
            turn_start_ms: arg.and_then(|arg| arg.turn_start_ms),
        }
    }
    fn clean(&self, ws: &str) -> bool {
        // unreadable git means unsaved work may be there: never claim it clean
        let Some(root) = self.run.meta.parent() else {
            return false;
        };
        let state = crate::state_read::reported(&self.run.meta);
        state
            .and_then(|text_s| claims_from_state(&text_s, root, ws))
            .is_some_and(|claims| git_clean(&claims, &SystemGit, &self.heads))
    }
    fn has_agent_up(&self, ws: &str) -> bool {
        self.ws(ws).is_none_or(|writer| writer.has_agent_pane)
    }
    fn waits_on_checks(&self, ws: &str) -> bool {
        self.woken.contains(ws) || self.ws(ws).is_some_and(|writer| writer.waits_on_checks)
    }
    fn focused(&self) -> Option<String> {
        self.facts.focused.clone()
    }
}

impl WatchRepos for Port<'_> {
    fn slug(&self, repo: &str) -> Option<String> {
        self.facts.repos.get(repo).cloned().flatten()
    }
    fn repo_of(&self, slug: &str) -> Option<String> {
        self.facts
            .repos
            .iter()
            .find(|(_, text_s)| {
                text_s
                    .as_deref()
                    .is_some_and(|text_s| text_s.eq_ignore_ascii_case(slug))
            })
            .map(|(name, _)| name.clone())
    }
    fn layers(&self, repo: &str, branch: &str) -> Vec<String> {
        self.facts
            .stacks
            .get(repo)
            .and_then(|text_s| {
                text_s
                    .display
                    .iter()
                    .find(|left| left.iter().any(|second| second == branch))
            })
            .filter(|left| left.len() > 1)
            .cloned()
            .unwrap_or_default()
    }
    fn stack_layers(&self, repo: &str, branch: &str) -> Option<Vec<StackLayer>> {
        self.facts
            .stacks
            .get(repo)?
            .local
            .iter()
            .find(|left| left.iter().any(|item| item.branch == branch))
            .filter(|left| left.len() > 1)
            .map(|left| {
                left.iter()
                    .map(|item| StackLayer {
                        branch: item.branch.clone(),
                        pr: item.pr,
                    })
                    .collect()
            })
    }
    fn holder(&self, repo: &str, branch: &str, pr: u64) -> Result<Option<String>, String> {
        let root = self.run.meta.parent().ok_or("the meta dir has no parent")?;
        let layer = Layer {
            branch: branch.to_owned(),
            pr: Some(pr),
        };
        holder(root, &self.state(), repo, &layer, &|wt| {
            self.heads.branch(wt)
        })
        .map_err(|error| error.to_string())
    }
}

impl WatchActs for Port<'_> {
    fn is_removing(&self, writer: &Workspace) -> bool {
        let Some(removing) = &writer.removing else {
            return false;
        };
        if let Some(pid) = removing.pid {
            return u32::try_from(pid).is_ok_and(pid_alive);
        }
        parse_utc(&removing.since)
            .is_some_and(|since| epoch_ms().saturating_sub(since) < REMOVING_GRACE_MS)
    }
    fn remove(&mut self, ws: &str) -> Option<String> {
        match self.effect("remove", &json!({ "ws": ws }), READ_MS) {
            Ok(Value::String(refusal)) => Some(refusal),
            Ok(_) => None,
            Err(err) => Some(err.to_string()),
        }
    }
    fn deliver(
        &mut self,
        entry: &WatchEntry,
        prompt: &str,
        causes: &[Cause],
    ) -> Result<String, pass::Failure> {
        let entry = serde_json::to_value(entry).map_err(|err| err.to_string())?;
        self.effect(
            "deliver",
            &json!({ "entry": entry, "prompt": prompt, "causes": causes }),
            DELIVER_MS,
        )
        .map(|value| value.as_str().unwrap_or("sent").to_owned())
    }
    fn clear(&mut self, ws: &str, gone: &[Cause]) {
        let gone: Vec<String> = gone.iter().map(Cause::group).collect();

        if !ob_fs::inbox::clear_groups(&self.run.meta, ws, &gone, &SystemPace) {
            tracing::warn!("watch: could not clear {ws}'s settled messages");
        }
    }
    fn nudge(
        &mut self,
        ws: &str,
        (prompt, label): (&str, &NudgeLabel),
        causes: &[Cause],
    ) -> Result<(), pass::Failure> {
        let input = json!({ "ws": ws, "prompt": prompt, "label": label, "causes": causes });

        self.effect("nudge", &input, DELIVER_MS).map(|_| ())
    }
}

/// The command words of a child, without its flags and values: `watch tick`.
fn child_name(args: &[String]) -> String {
    args.iter()
        .take_while(|word| !word.starts_with('-'))
        .take(3)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Like `exec`, but a non-zero exit still gives what was printed.
fn exec_any(rt: &Handle, argv: &[String], ms: u64) -> String {
    let Some((program, rest)) = argv.split_first() else {
        return String::new();
    };
    rt.block_on(async {
        let started = std::time::Instant::now();
        let mut cmd = tokio::process::Command::new(program);
        let Ok(child) = crate::meter::ask(&mut cmd)
            .args(rest)
            .env("OVERBRIDGE_CALLER", "daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
        else {
            return String::new();
        };
        tokio::time::timeout(Duration::from_millis(ms), child.wait_with_output())
            .await
            .ok()
            .and_then(Result::ok)
            .map_or_else(String::new, |mut opts| {
                crate::meter::child(&child_name(rest), started, &mut opts.stderr);
                ob_meter::gh::spawned(
                    program,
                    rest,
                    opts.status.success(),
                    &String::from_utf8_lossy(&opts.stderr),
                );
                if !opts.status.success() {
                    tracing::warn!(
                        "{program} exited with {}{}",
                        opts.status,
                        crate::job_record::last_line(&opts.stderr)
                    );
                }
                String::from_utf8_lossy(&opts.stdout).into_owned()
            })
    })
}

fn status_of(state: &State, report: &WatchReport, now: u64) -> Value {
    let mut status = json!({
        "at": iso(ob_history::num::to_f64(now)),
        "watched": state.watching.as_ref().map_or(0, BTreeMap::len),
        "notWatched": report.not_watched.iter().map(|(key, reason)| json!({ "key": key, "reason": reason })).collect::<Vec<_>>(),
    });
    if let Some(fields) = status.as_object_mut() {
        if let Some(error) = &report.error {
            fields.insert("error".into(), json!(error));
        }
        if !report.nudge.duplicates.is_empty() {
            let dupes: Vec<Value> = report
                .nudge
                .duplicates
                .iter()
                .map(|(ws, of)| json!({ "ws": ws, "of": of }))
                .collect();
            fields.insert("duplicates".into(), Value::Array(dupes));
        }
    }
    status
}

/// Whether a tick is due, and if so, take it: one state edit under the lock, so a sidebar's tick
/// and this one never both claim it.
fn claim(run: &WatchRunner, now: u64, interval: u64) -> bool {
    let done = update_json(
        &run.meta.join("state.json"),
        (&run.meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        State::default,
        |text_s: &mut State| {
            Ok::<bool, std::convert::Infallible>(claim_watch(text_s, now, interval))
        },
    );
    match done {
        Ok(taken) => taken,
        Err(UpdateError::Fs(err)) => {
            tracing::warn!(error = %err, "watch: could not claim the tick");
            false
        }
        Err(UpdateError::Aborted(never)) => match never {},
    }
}

/// Take the watch tick for this daemon unless a live process holds it.
fn take_flight(run: &WatchRunner) -> bool {
    let pid = u64::from(run.pid);
    update_json(
        &run.meta.join("state.json"),
        (&run.meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        State::default,
        |text_s: &mut State| {
            Ok::<bool, std::convert::Infallible>(take_single_flight(text_s, pid, |holder| {
                u32::try_from(holder).is_ok_and(pid_alive)
            }))
        },
    )
    .unwrap_or_else(|err| {
        tracing::warn!(error = %err, "watch: could not take the tick");
        false
    })
}

/// Holds the tick for its scope: a panic still lets go of `State.watchPid`.
struct Flight<'a>(&'a WatchRunner);

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        release_flight(self.0);
    }
}

fn release_flight(run: &WatchRunner) {
    let pid = u64::from(run.pid);
    let _released = update_json(
        &run.meta.join("state.json"),
        (&run.meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        State::default,
        |text_s: &mut State| {
            release_watch(text_s, pid);
            Ok::<(), std::convert::Infallible>(())
        },
    );
}

/// One beat of the watch.
///
/// When the interval has come, take the tick, run the pre-tick effects, the PR tick, then the
/// blockers and the review environments. `Skipped` when it was not due or another process holds it.
#[must_use]
pub(crate) fn beat(run: &WatchRunner, rt: &Handle, first: bool) -> Beat {
    let interval = if first {
        WATCH_STARTUP_MS
    } else {
        WATCH_TICK_MS
    };
    if !claim(run, epoch_ms(), interval) || !take_flight(run) {
        return Beat::Skipped;
    }
    let _flight = Flight(run);
    tick(run, rt)
}

/// How a beat ended.
#[derive(Debug)]
pub(crate) enum Beat {
    /// Not due, held by another process, or nothing to watch.
    Skipped,
    /// The tick ran.
    Ran(Box<WatchReport>),
}

/// Write a resume brief for each workspace whose agent left a turn unfinished; the effect holds the gates.
fn resume_interrupted(port: &Port<'_>, meta: &Path) {
    let boot = ob_fs::owed::boot_id();
    let left: Vec<String> = port
        .state()
        .workspaces
        .keys()
        .filter(|ws| ob_fs::owed::abandoned(meta, ws, &boot, &pid_alive).is_some())
        .cloned()
        .collect();

    for ws in left {
        if let Err(err) = port.effect("resume-interrupted", &json!({ "ws": ws }), DELIVER_MS) {
            tracing::warn!("watch: resuming {ws}: {err}");
        }
    }
}

/// Wake each workspace its inbox calls for; the effect holds the gates.
fn wake_from_inbox(port: &Port<'_>, meta: &Path, enabled: bool) {
    let now = WatchStore::now(port);
    let called: Vec<String> = port
        .state()
        .workspaces
        .iter()
        .filter(|(ws, record)| {
            ob_watch::calls_for_wake(
                record.iceboxed.as_ref(),
                &ob_fs::inbox::waking(meta, ws),
                now,
                enabled && ob_fs::inbox::stranded(meta, ws, now),
            )
        })
        .map(|(ws, _)| ws.clone())
        .collect();

    if called.is_empty() {
        port.record(&Note::idle(
            ("watch", "inbox-wake"),
            "no inbox event waits for a wake",
        ));
    }
    for ws in called {
        let why = match port.effect(
            "inbox-wake",
            &json!({ "ws": ws, "restart": enabled }),
            DELIVER_MS,
        ) {
            Ok(Value::Bool(true)) => continue,
            Ok(_declined) => "an inbox event waits, but it may not be woken yet".to_owned(),
            Err(err) => {
                tracing::warn!("watch: waking {ws} for its inbox: {err}");
                format!("failed: {err}")
            }
        };
        port.record(&Note::idle(("watch", "inbox-wake"), &why).ws(&ws));
    }
}

fn tick(run: &WatchRunner, rt: &Handle) -> Beat {
    let mut port = Port {
        run,
        rt,
        facts: Facts::default(),
        woken: BTreeSet::new(),
        journal: ob_automation::root_log(run.meta.parent().unwrap_or(&run.meta), &run.meta),
        heads: Heads::default(),
        held: RefCell::default(),
    };
    port.soft("local-review", "the local review tick");
    port.soft("prs", "the @prs refresh");
    // damage read as no workspaces would clear their queued checks
    let Some(read) = crate::state_read::known(&run.meta) else {
        return Beat::Skipped;
    };
    port.held.replace(read);
    let woken = {
        let state = port.state();
        let removing = |record: &Workspace| port.is_removing(record);
        let mut reach = |kind: &str, input: &Value| {
            port.effect(kind, input, DELIVER_MS)
                .map_err(|err| Refusal::from(err.to_string()))
        };

        wake_live::run(&port.journal, (&run.meta, &state), &removing, &mut reach)
    };
    port.woken = woken.woken().into_iter().collect();
    match read_facts(&run.meta, &run.tops)
        .and_then(|value| serde_json::from_value::<Facts>(value).map_err(|err| err.to_string()))
    {
        Ok(facts) => port.facts = facts,
        Err(err) => {
            tracing::warn!(
                error = err,
                "watch: could not read the snapshot; no tick this beat"
            );
            port.record(&Note::idle(
                ("watch", "scan"),
                "could not read the snapshot",
            ));
            return Beat::Skipped;
        }
    }
    // above the gates below: the window shows release notes with the watch off too
    port.refresh_releases();
    port.record_ci_jobs();
    let enabled = port.config().enabled;
    if !enabled && !port.facts.reviews_on {
        resume_interrupted(&port, &run.meta);
        wake_from_inbox(&port, &run.meta, enabled);
        return Beat::Skipped;
    }
    let report = enabled.then(|| {
        let report = watch_tick(&mut port);
        run.machine
            .keep_watch(status_of(&port.state(), &report, epoch_ms()));
        port.deliver_comments();
        port.refresh_main_ci();
        report
    });
    port.soft("blockers", "the PR blocker pass");
    port.soft("armada", "the armada pass");
    if port.facts.reviews_on {
        port.soft("reviews", "the review tick");
    }
    // last, so an event written this beat wakes this beat
    resume_interrupted(&port, &run.meta);
    wake_from_inbox(&port, &run.meta, enabled);
    report.map_or(Beat::Skipped, |row| Beat::Ran(Box::new(row)))
}

/// Clears the busy flag when the beat ends, even by a panic.
struct Busy(Arc<AtomicBool>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The daemon's watch timer: polls often, ticks when due, and never two at once.
#[derive(Debug)]
pub(crate) struct WatchTimer {
    run: WatchRunner,
    busy: Arc<AtomicBool>,
    started: Arc<AtomicBool>,
}

impl WatchTimer {
    /// A timer for `run`.
    #[must_use]
    pub(crate) fn new(run: WatchRunner) -> Self {
        Self {
            run,
            busy: Arc::new(AtomicBool::new(false)),
            started: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Start a beat on a blocking thread unless the last one is still running.
    pub(crate) fn poll(&self) {
        if self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let run = self.run.clone();
        let busy = Busy(Arc::clone(&self.busy));
        let started = Arc::clone(&self.started);
        let rt = Handle::current();
        tokio::task::spawn_blocking(move || {
            let _busy = busy;
            let first = !started.swap(true, Ordering::AcqRel);
            if let Beat::Ran(report) = crate::meter::tally("watch-tick", || beat(&run, &rt, first))
            {
                tracing::info!(
                    enrolled = report.enrolled.len(),
                    fired = report.fired.len(),
                    removed = report.removed.len(),
                    dropped = report.dropped.len(),
                    nudged = report.nudge.nudged.len(),
                    "watch tick"
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap()
    }

    /// A shim that records each call's kind in `<dir>/calls` and prints nothing.
    fn recording_shim(dir: &Path) -> Vec<String> {
        [
            "sh",
            "-c",
            "echo \"$3\" >> \"$0\"",
            &dir.join("calls").to_string_lossy(),
        ]
        .map(str::to_owned)
        .to_vec()
    }

    fn setup(state: &Value) -> (tempfile::TempDir, WatchRunner) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("state.json"), state.to_string()).unwrap();
        let run = WatchRunner {
            meta: dir.path().to_path_buf(),
            pid: std::process::id().saturating_add(1),
            shim: recording_shim(dir.path()),
            machine: Arc::default(),
            lists: PrListStore::default(),
            tops: TopStore::default(),
            core: None,
            fetched: Arc::default(),
        };
        (dir, run)
    }

    fn state_of(dir: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap()
    }

    fn calls(dir: &Path) -> Vec<String> {
        std::fs::read_to_string(dir.join("calls")).map_or_else(
            |_| Vec::new(),
            |ticket| ticket.lines().map(str::to_owned).collect(),
        )
    }

    #[test]
    fn a_live_other_holder_keeps_the_tick_and_nothing_runs() {
        let live = std::process::id();
        let (dir, run) = setup(&json!({ "version": 1, "workspaces": {}, "watchPid": live }));

        assert!(matches!(beat(&run, rt().handle(), true), Beat::Skipped));

        assert_eq!(calls(dir.path()), Vec::<String>::new());
        assert_eq!(state_of(dir.path())["watchPid"], json!(live));
    }

    #[test]
    fn a_dead_holder_is_taken_over_the_tick_runs_and_the_hold_is_released() {
        let mut gone = std::process::Command::new("true").spawn().unwrap();
        let dead = gone.id();
        gone.wait().unwrap();
        let (dir, run) = setup(
            &json!({ "version": 1, "workspaces": {}, "watchPid": dead, "futureField": { "a": [1, 2] } }),
        );

        drop(beat(&run, rt().handle(), true));

        assert_eq!(
            calls(dir.path()),
            ["local-review", "prs", "blockers", "armada"].map(str::to_owned)
        );
        let after = state_of(dir.path());
        assert_eq!(after.get("watchPid"), None);
        assert_eq!(after["futureField"], json!({ "a": [1, 2] }));
    }

    #[test]
    fn a_tick_claimed_this_interval_is_not_taken_again() {
        let (dir, run) = setup(&json!({ "version": 1, "workspaces": {} }));
        let handle = rt();

        drop(beat(&run, handle.handle(), true));
        let first = calls(dir.path()).len();
        drop(beat(&run, handle.handle(), false));

        assert_eq!((first, calls(dir.path()).len()), (4, 4));
        assert!(state_of(dir.path())["watchAt"].as_u64().is_some());
    }

    #[test]
    fn reviews_are_on_only_when_review_env_is_enabled() {
        let on = |cfg| reviews_on(&cfg);

        assert_eq!(
            [
                on(json!({ "reviewEnv": { "enabled": true } })),
                on(json!({}))
            ],
            [true, false]
        );
    }

    #[test]
    fn the_facts_document_the_typescript_side_prints_reads_into_the_port() {
        let doc = json!({
            "watch": { "enabled": true, "bots": [] },
            "focused": "ws1",
            "workspaces": { "ws1": {
                "agent": { "state": "done", "atMs": 5, "turnStartMs": 3 },
                "cache": { "prsOpen": true, "merged": { "app": "abc" }, "title": "t" },
                "hasAgentPane": true, "waitsOnChecks": true, "proposals": 2, "removing": false
            } },
            "repos": { "app": "acme/app" },
            "stacks": {},
        });
        let facts: Facts = serde_json::from_value(doc).unwrap();
        let ws = &facts.workspaces["ws1"];

        assert_eq!(
            (
                facts.focused.as_deref(),
                ws.agent.at_ms,
                ws.agent.turn_start_ms,
                ws.has_agent_pane,
                ws.waits_on_checks,
                ws.proposals,
                ws.cache.prs_open,
                ws.cache.merged.is_some(),
                facts.repos["app"].as_deref()
            ),
            (
                Some("ws1"),
                Some(5),
                Some(3),
                true,
                true,
                2,
                Some(true),
                true,
                Some("acme/app")
            )
        );
    }

    #[test]
    fn the_snapshot_is_read_from_the_meta_dir_without_the_typescript_side() {
        let root = tempfile::tempdir().unwrap();
        let meta = root.path().join(".overbridge");
        std::fs::create_dir_all(meta.join("agent")).unwrap();
        std::fs::write(
            meta.join("state.json"),
            json!({ "version": 1, "workspaces": { "ws1": { "repos": {} } } }).to_string(),
        )
        .unwrap();
        std::fs::write(
            meta.join("agent").join("ws1.turn.json"),
            r#"{"startedAt":3}"#,
        )
        .unwrap();

        // a live supervisor is this machine's agent
        std::fs::write(
            meta.join("agent").join("ws1.launcher.json"),
            json!({ "pid": std::process::id(), "child": std::process::id() }).to_string(),
        )
        .unwrap();

        let facts = read_facts(&meta, &TopStore::default()).unwrap();

        assert_eq!(
            (
                facts["workspaces"]["ws1"]["agent"]["turnStartMs"].clone(),
                facts["workspaces"]["ws1"]["hasAgentPane"].clone(),
                facts["workspaces"]["ws1"]["proposals"].clone(),
                facts["workspaces"]["ws1"]["waitsOnChecks"].clone(),
                facts["repos"].clone(),
            ),
            (json!(3), json!(true), json!(0), json!(false), json!({}))
        );
    }

    #[test]
    fn a_dropped_busy_flag_is_clear_even_after_a_panic() {
        let flag = Arc::new(AtomicBool::new(true));
        let held = Arc::clone(&flag);
        let result = std::panic::catch_unwind(move || {
            let _busy = Busy(held);
            panic!("the beat failed");
        });

        assert!(result.is_err());
        assert!(!flag.load(Ordering::Acquire));
    }
}
