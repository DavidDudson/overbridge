//! One watch tick.
//!
//! Enroll the workspaces that finished and the PRs on the @prs list, remove
//! the idle ones, fire each entry's triggers and nudge idle workspaces whose PR has needs. Every rule is `ob-watch`'s; this
//! module is the order they run in and the state edits between them, over a [`WatchPort`] that holds every read and effect, so a
//! tick is tested with fakes.
//!
//! `State.watching` iterates by key (`BTreeMap`): when one workspace holds two entries with a
//! trigger each, or more than `MAX_RESPAWNS_PER_TICK` entries need a workspace, key order decides
//! which goes first.

use ob_fs::inbox::WakeClass;
use ob_machine::pass;
use std::collections::{BTreeMap, BTreeSet};

use ob_automation::Note;
use ob_gh::PrContext;
use ob_proto::Extra;
use ob_proto::agent::AgentState;
use ob_proto::state::{AgentKind, State, WatchEntry, WatchFired, Workspace};
use ob_sweep::is_orchestration_tab;
use ob_time::parse_utc;
use ob_watch::{
    Cause, CauseKind, DigestSource, DraftHold, EnrollFacts, Fresh, MainBreak, NudgeLabel, PrFacts,
    TaskLayer, Trigger, TriggerGate, WATCH_RETRY_MS, WatchConfig, WatchedClaim, digest_of,
    draft_hold_of, enroll_entry, find_watch_key, holds_watched_branch, idle_expired, is_paused,
    is_resting, main_break_of, mark_failed, mark_fired, match_watch_key, TriggerKind, prompt_for, rearm_fired,
    retry_held, should_watch, stopped_since_watch, triggers_for, wants_of, watch_key,
    watched_claims,
};

use crate::watch_nudge::{NudgeInput, NudgeReport, StackLayer, nudge_tick};
use ob_machine::reclaim_run::iso;
use tracing::Level;

/// The @prs list is trusted for triggers while younger than this; the tick refreshes it first.
pub const WATCH_ROWS_MAX_AGE_MS: u64 = 15 * 60_000;

/// How long after a fire a missing agent still counts as starting.
pub const AGENT_START_GRACE_MS: u64 = 5 * 60_000;

/// Most workspaces a tick recreates for PRs that have none, so many conflicting PRs do not all open
/// at once.
pub const MAX_RESPAWNS_PER_TICK: usize = 2;

/// The name of the workspace the watch creates for a PR no workspace holds.
#[must_use]
pub fn watch_workspace_name(repo: &str, pr: u64) -> String {
    format!("watch-{repo}-{pr}")
}

/// The @prs rows a tick reads, and whether they hold every open PR (so a PR missing from them is closed or merged).
#[derive(Debug, Clone, Default)]
pub struct WatchRows {
    /// The open rows.
    pub rows: Vec<PrFacts>,
    /// The list is shorter than a page, so a PR missing from it is gone.
    pub complete: bool,
    /// The owners the list searches, lowercased; none means every owner.
    pub owners: Vec<String>,
}

impl WatchRows {
    /// Whether the list searches `slug`'s owner: a PR it does not search can never be read from it.
    #[must_use]
    pub fn covers(&self, slug: &str) -> bool {
        let owner = slug.split('/').next().unwrap_or_default().to_lowercase();
        self.owners.is_empty() || self.owners.contains(&owner)
    }
}

/// What the hook last recorded of a workspace's agent.
#[derive(Debug, Clone, Default)]
pub struct AgentInfo {
    /// Its state.
    pub state: Option<AgentState>,
    /// When it was recorded (ms).
    pub at_ms: Option<u64>,
    /// When its last turn started (ms).
    pub turn_start_ms: Option<u64>,
}

/// What the sidebar's cache holds of a workspace's PRs.
#[derive(Debug, Clone, Default)]
pub struct WsCache {
    /// Every claimed PR is open.
    pub prs_open: Option<bool>,
    /// Any has merged.
    pub merged: bool,
    /// The PR title.
    pub title: Option<String>,
}

/// A held context bundle and the file it is in.
#[derive(Debug, Clone)]
pub struct HeldContext {
    /// The bundle.
    pub bundle: PrContext,
    /// Where it is on disk.
    pub file: String,
}

/// The state file, the clock and the log.
pub trait WatchStore {
    /// The root `watch` block.
    fn config(&self) -> WatchConfig;
    /// A fresh read of `state.json`.
    fn state(&self) -> State;
    /// Change `state.json` under its lock.
    fn update(&mut self, change: &mut dyn FnMut(&mut State));
    /// Now, in ms since the epoch.
    fn now(&self) -> u64;
    /// One log line.
    fn log(&self, level: Level, line: &str);
}

/// What the PR list and its context bundles hold.
pub trait WatchPrs {
    /// The @prs list, or none when it is too old or failed: no trigger fires and no entry is dropped then.
    fn rows(&self) -> Option<WatchRows>;
    /// The held context bundle of `slug#pr`: a cache read, never a GitHub call.
    fn context(&self, slug: &str, pr: u64) -> Option<HeldContext>;
    /// The failing checks on each repo's default branch; a repo it cannot read is absent.
    fn main_red(&self, slugs: &[String]) -> BTreeMap<String, MainBreak>;
    /// What the sidebar cache holds of the workspace's PRs.
    fn cache(&self, ws: &str) -> WsCache;
    /// Change proposals `ws` has open.
    fn open_proposals(&self, ws: &str) -> u64;
}

/// A workspace's agent, its work tree and what it waits on.
pub trait WatchAgents {
    /// The agent's state.
    fn agent(&self, ws: &str) -> AgentInfo;
    /// No uncommitted, stashed or unpushed work.
    fn clean(&self, ws: &str) -> bool;
    /// Whether the workspace has its agent up on the server.
    fn has_agent_up(&self, ws: &str) -> bool;
    /// Results were just delivered to `ws` for checks it waits on.
    fn waits_on_checks(&self, ws: &str) -> bool;
    /// The tab in view: never removed under the user.
    fn focused(&self) -> Option<String>;
}

/// Repos, stacks and which workspace holds a branch.
pub trait WatchRepos {
    /// The GitHub `owner/name` of a registered repo.
    fn slug(&self, repo: &str) -> Option<String>;
    /// The registered repo of a GitHub `owner/name`.
    fn repo_of(&self, slug: &str) -> Option<String>;
    /// The branches of the multi-layer stack `branch` sits in, or none.
    fn layers(&self, repo: &str, branch: &str) -> Vec<String>;
    /// The layers of the stack `branch` is in, bottom to top, when it has more than one.
    fn stack_layers(&self, repo: &str, branch: &str) -> Option<Vec<StackLayer>>;
    /// The workspace holding `branch` (or its PR) of `repo`, any layer of any stack.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the holder cannot be worked out, for example an unreadable stack catalog.
    fn holder(&self, repo: &str, branch: &str, pr: u64) -> Result<Option<String>, String>;
}

/// What the watch does to a workspace.
pub trait WatchActs {
    /// Whether `w` is being removed right now.
    fn is_removing(&self, item: &Workspace) -> bool;
    /// Start removing `ws` as watched and idle; a refusal says why.
    fn remove(&mut self, ws: &str) -> Option<String>;
    /// Hand `prompt` to the entry's workspace: put it in its inbox, reopen its agent, or recreate the workspace. Says what it did.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the prompt cannot be delivered.
    fn deliver(
        &mut self,
        entry: &WatchEntry,
        prompt: &str,
        causes: &[Cause],
    ) -> Result<String, pass::Failure>;
    /// Supersede the inbox messages of `ws` about causes that are gone.
    fn clear(&mut self, ws: &str, gone: &[Cause]);
    /// Put `prompt` in the inbox of the live agent of `ws`; never reopens a tab or recreates a workspace.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the prompt cannot be delivered to the agent.
    fn nudge(
        &mut self,
        ws: &str,
        said: (&str, &NudgeLabel),
        causes: &[Cause],
    ) -> Result<(), pass::Failure>;
}

/// `entry` as sent: a conflict task also records the files it named.
fn marked(entry: &WatchEntry, triggers: &[Trigger], now: &str, row: &PrFacts) -> WatchEntry {
    let sent = mark_fired(entry, triggers, now);
    if !triggers.iter().any(|one| one.kind == TriggerKind::Conflict) {
        return sent;
    }

    WatchEntry {
        fired: sent.fired.map(|fired| WatchFired {
            conflict_files: row.conflict_files.clone(),
            ..fired
        }),
        ..sent
    }
}

/// What the clone says a PR's base merge would do.
pub trait WatchGit {
    /// The files `head` conflicts in with its base, or none when it could not be measured.
    fn conflict_files(&self, repo: &str, slug: &str, pr: u64, head: &str) -> Option<Vec<String>>;
}

/// Where a tick says what it did and what it did not.
pub trait WatchJournal {
    fn record(&self, note: &Note<'_>);
}

/// What one tick reads and does; tests fake every part.
pub trait WatchPort:
    WatchStore + WatchPrs + WatchAgents + WatchRepos + WatchActs + WatchJournal + WatchGit
{
}

impl<Item> WatchPort for Item where
    Item: WatchStore
        + WatchPrs
        + WatchAgents
        + WatchRepos
        + WatchActs
        + WatchJournal
        + WatchGit
{
}

/// One task sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fired {
    /// The watch key.
    pub key: String,
    /// What was sent.
    pub prompt: String,
    /// What happened.
    pub outcome: String,
}

/// What a tick did, for `overbridge watch tick` to print and tests to read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchReport {
    /// Keys newly watched.
    pub enrolled: Vec<String>,
    /// Workspaces removed as idle.
    pub removed: Vec<String>,
    /// Tasks sent.
    pub fired: Vec<Fired>,
    /// Keys no longer watched.
    pub dropped: Vec<String>,
    /// Open PRs on the list the watch does not hold, each with why.
    pub not_watched: Vec<(String, String)>,
    /// Why the tick could read no PR state.
    pub error: Option<String>,
    /// What the nudges did.
    pub nudge: NudgeReport,
}

/// The agent of a workspace; Claude for a record with none.
pub(crate) fn agent_of(item: &Workspace) -> AgentKind {
    item.agent.clone().unwrap_or(AgentKind::Claude)
}

const fn cause_word(kind: CauseKind) -> &'static str {
    match kind {
        CauseKind::Retarget => "merged parent",
        CauseKind::Conflict => "merge conflict",
        CauseKind::Ci => "failed CI",
        CauseKind::Review => "review comments",
    }
}

fn iso_ms(ms: u64) -> String {
    iso(ob_history::num::to_f64(ms))
}

/// A workspace the watch may act on: there, not being removed and not iceboxed (thaw brings that one back).
fn actionable(port: &impl WatchPort, item: Option<&Workspace>) -> bool {
    item.is_some_and(|item| {
        item.review.is_none() && !port.is_removing(item) && item.iceboxed.is_none()
    })
}

/// A workspace a task can be sent to: actionable, or iceboxed for a reason a task thaws.
fn takes_tasks(port: &impl WatchPort, item: &Workspace) -> bool {
    item.review.is_none()
        && !port.is_removing(item)
        && item
            .iceboxed
            .as_ref()
            .is_none_or(|ice| ob_watch::thaws(&ice.reason(), WakeClass::Task))
}

/// The open row of `slug#pr` in `read`, matched without case.
pub(crate) fn row_of<'a>(read: &'a WatchRows, slug: &str, pr: u64) -> Option<&'a PrFacts> {
    read.rows
        .iter()
        .find(|reply| reply.repo.eq_ignore_ascii_case(slug) && reply.number == pr)
}

/// A tick's gates: the default branches' red checks for its failing PRs (read once, shared with the nudges) and what holds a
/// trigger back.
#[derive(Debug)]
pub struct Gates {
    now: u64,
    hold_hours: i64,
    skip_main_red: bool,
    /// The red checks of each repo's default branch.
    red: BTreeMap<String, MainBreak>,
}

impl Gates {
    fn of(port: &impl WatchPort, read: Option<&WatchRows>, config: &WatchConfig) -> Self {
        let slugs: Vec<String> = read.map_or_else(Vec::new, |reply| {
            reply
                .rows
                .iter()
                .filter(|reply| {
                    reply.ci.as_deref() == Some("failure")
                        && reply.failing.as_ref().is_some_and(|file| !file.is_empty())
                })
                .map(|reply| reply.repo.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        });
        let broken = if slugs.is_empty() {
            BTreeMap::new()
        } else {
            port.main_red(&slugs)
        };
        Self {
            now: port.now(),
            hold_hours: config.draft_hold_hours,
            skip_main_red: config.skip_main_red,
            red: broken,
        }
    }

    /// The trigger gate of one row on this tick.
    #[must_use]
    pub fn of_row(&self, row: &PrFacts) -> TriggerGate {
        TriggerGate {
            draft: draft_hold_of(
                row.draft,
                row.head_pushed_at.as_deref(),
                self.now,
                self.hold_hours,
            ),
            main_failing: if self.skip_main_red {
                main_break_of(&self.red, &row.repo)
                    .map_or_else(Vec::new, |item| item.failing.clone())
            } else {
                Vec::new()
            },
        }
    }
}

/// The layer `entry` names when its workspace claims another layer of the stack, so the task says where to move.
fn layer_of(state: &State, entry: &WatchEntry) -> Option<TaskLayer> {
    let claimed = state
        .workspaces
        .get(&entry.ws)?
        .repos
        .get(&entry.repo)?
        .branch
        .as_deref()?;
    (claimed != entry.branch).then(|| TaskLayer {
        repo: entry.repo.clone(),
        branch: entry.branch.clone(),
    })
}

/// One claim of a workspace being enrolled.
#[derive(Clone, Copy)]
struct Enrolling<'a> {
    ws: &'a str,
    item: &'a Workspace,
    claim: &'a WatchedClaim,
}

struct Tick<'a, Param> {
    port: &'a mut Param,
    config: WatchConfig,
    report: WatchReport,
}

impl<Param: WatchPort> Tick<'_, Param> {
    /// The task for `triggers` on `slug#pr`. It digests the held context bundle only when that is
    /// of the fired head and was read since the PR last changed (an older one would describe stale
    /// threads and failures).
    fn task_for(&self, triggers: &[Trigger], row: &PrFacts, layer: Option<&TaskLayer>) -> String {
        let digest = row
            .head
            .as_deref()
            .and_then(|head| {
                self.port
                    .context(&row.repo, row.number)
                    .map(|held| (head, held))
            })
            .filter(|(head, held)| {
                held.bundle.head_sha == *head
                    && row
                        .updated_at
                        .as_deref()
                        .is_none_or(|unit| held.bundle.updated_at.as_str() >= unit)
            })
            .and_then(|(_, held)| {
                digest_of(
                    DigestSource {
                        bundle: &held.bundle,
                        file: &held.file,
                        age_ms: self.port.now().saturating_sub(held.bundle.built_at),
                    },
                    wants_of(triggers),
                )
            });
        prompt_for(triggers, &row.url, digest.as_deref(), layer)
    }

    fn holds_entry(&self, state: &State, entry: &WatchEntry) -> bool {
        holds_watched_branch(state, entry, &|repo, branch| self.port.layers(repo, branch))
            || self
                .port
                .holder(&entry.repo, &entry.branch, entry.pr)
                .map_or(true, |owner| owner.as_deref() == Some(entry.ws.as_str()))
    }

    /// Watch every claimed PR of each workspace that has finished with its PRs open since the watch first ran. Only a PR on the
    /// @prs list is taken: that list holds only your own PRs, so a PR someone else opened is never watched.
    fn enroll(&mut self, state: &State, read: &WatchRows) {
        for (ws, item) in &state.workspaces {
            if item.review.is_some()
                || item.admin.is_some()
                || is_orchestration_tab(ws)
                || self.port.is_removing(item)
                || item.iceboxed.is_some()
            {
                continue;
            }
            for claim in watched_claims(item) {
                let owner = Enrolling {
                    ws,
                    item,
                    claim: &claim,
                };
                self.enroll_claim(state, read, &owner);
            }
        }
    }

    fn enroll_claim(&mut self, state: &State, read: &WatchRows, owner: &Enrolling<'_>) {
        let Enrolling { ws, item, claim } = *owner;
        let (repo, branch, pr) = (claim.repo.as_str(), claim.branch.as_str(), claim.pr);
        let now = self.port.now();
        let agent = self.port.agent(ws);
        let Some(slug) = self.port.slug(repo) else {
            return;
        };
        if !stopped_since_watch(agent.at_ms, state.watch_since) || row_of(read, &slug, pr).is_none()
        {
            return;
        }
        // an entry stored under another spelling of the owner is the same PR: read and write it under that key
        let key = find_watch_key(state.watching.as_ref(), &slug, pr)
            .unwrap_or_else(|| watch_key(&slug, pr));
        if match_watch_key(state.unwatched.iter().flatten(), &slug, pr).is_some() {
            return;
        }
        let old = state.watching.as_ref().and_then(|meta| meta.get(&key));
        if old.is_some_and(is_paused) {
            return;
        }
        let read_from = iso_ms(agent.turn_start_ms.or(agent.at_ms).unwrap_or(now));
        // already watched from this turn: no git read needed
        if old.is_some_and(|other| {
            other.ws == ws
                && (other.noticed_at.as_str() >= read_from.as_str()
                    || other.turn_started_at.as_deref().unwrap_or("") >= read_from.as_str())
        }) {
            return;
        }
        let cache = self.port.cache(ws);
        let facts = EnrollFacts {
            state: agent.state.as_ref(),
            pr_open: cache.prs_open == Some(true) && !cache.merged,
        };
        if !should_watch(facts, || self.port.clean(ws)) {
            return;
        }
        let fresh = Fresh {
            repo: repo.to_owned(),
            slug,
            branch: branch.to_owned(),
            pr,
            ws: ws.to_owned(),
            title: cache.title.filter(|time| !time.is_empty()),
            // the resolved kind, so a later change to the root default never respawns this conversation in another agent
            agent: Some(agent_of(item)),
            launch: item.launch.clone(),
        };
        let now_iso = iso_ms(now);
        self.port.update(&mut |text| {
            let entry = enroll_entry(
                text.watching.as_ref().and_then(|meta| meta.get(&key)),
                &fresh,
                &now_iso,
                &read_from,
            );
            text.watching
                .get_or_insert_with(BTreeMap::new)
                .insert(key.clone(), entry);
        });
        self.port.record(
            &Note::done(("watch", "enroll"), "the agent stopped with its PR open")
                .ws(ws)
                .repo(repo)
                .target(&key),
        );
        self.report.enrolled.push(key);
    }

    /// The workspace and claim holding `slug#pr`, any layer of any claim; the watch delivers to it.
    fn claim_of(
        &self,
        state: &State,
        slug: &str,
        pr: u64,
        branch: Option<&str>,
    ) -> Option<(String, Workspace, String, String)> {
        // a workspace being removed still holds the branch until it is gone: fire waits for it, so no second one is made
        state
            .workspaces
            .iter()
            .filter(|(ws, item)| item.review.is_none() && !is_orchestration_tab(ws))
            .find_map(|(ws, item)| {
                let (repo, held) = self.held_by(item, slug, pr, branch)?;
                Some((ws.clone(), item.clone(), repo, held))
            })
    }

    /// The repo and branch of the claim in `item` that holds `slug#pr`.
    fn held_by(
        &self,
        item: &Workspace,
        slug: &str,
        pr: u64,
        branch: Option<&str>,
    ) -> Option<(String, String)> {
        item.repos.iter().find_map(|(repo, elem)| {
            let held = elem.branch.as_deref().filter(|right| !right.is_empty())?;
            let holds = elem.pr == Some(pr) || self.holds_branch(repo, held, branch);
            let same = || {
                self.port
                    .slug(repo)
                    .is_some_and(|text| text.eq_ignore_ascii_case(slug))
            };
            (holds && same()).then(|| (repo.clone(), held.to_owned()))
        })
    }

    /// Whether `claimed`, or a layer of its stack, is the `wanted` branch.
    fn holds_branch(&self, repo: &str, claimed: &str, wanted: Option<&str>) -> bool {
        wanted.is_some_and(|right| {
            claimed == right
                || self
                    .port
                    .layers(repo, claimed)
                    .iter()
                    .any(|line| line == right)
        })
    }

    /// Watch every open PR on the @prs list that no entry holds, whatever its workspace does or its silence; a PR it cannot hold
    /// goes in the report with why.
    fn enroll_listed(&mut self, state: &State, read: &WatchRows) {
        let now_iso = iso_ms(self.port.now());
        for row in read.rows.iter().filter(|reply| !reply.merged) {
            self.enroll_row(state, row, &now_iso);
        }
    }

    /// Watch one listed PR, or report why it is not.
    fn enroll_row(&mut self, state: &State, row: &PrFacts, now_iso: &str) {
        let key = find_watch_key(state.watching.as_ref(), &row.repo, row.number)
            .unwrap_or_else(|| watch_key(&row.repo, row.number));
        if let Some(held) = state.watching.as_ref().and_then(|meta| meta.get(&key)) {
            if is_paused(held) {
                self.report
                    .not_watched
                    .push((key, "paused from @prs (w resumes it)".into()));
            }
            return;
        }
        if match_watch_key(state.unwatched.iter().flatten(), &row.repo, row.number).is_some() {
            self.report.not_watched.push((
                key,
                "stopped with watch rm (watch toggle resumes it)".into(),
            ));
            return;
        }
        let entry = match self.listed_entry(state, row, now_iso) {
            Ok(entry) => entry,
            Err(why) => {
                self.report.not_watched.push((key, why.to_string()));
                return;
            }
        };
        self.port.record(
            &Note::done(("watch", "enroll"), "listed on @prs")
                .ws(&entry.ws)
                .repo(&entry.repo)
                .target(&key),
        );
        let mut put = Some(entry);
        self.port.update(&mut |text| {
            if let Some(err) = put.take() {
                text.watching
                    .get_or_insert_with(BTreeMap::new)
                    .insert(key.clone(), err);
            }
        });
        self.report.enrolled.push(key);
    }

    /// The entry that watches `row`'s PR, or why it cannot be held.
    fn listed_entry(
        &self,
        state: &State,
        row: &PrFacts,
        now_iso: &str,
    ) -> Result<WatchEntry, NotEnrolled> {
        let base =
            |repo: String, branch: String, ws: String, holder: Option<&Workspace>| WatchEntry {
                repo,
                slug: row.repo.clone(),
                branch,
                pr: row.number,
                ws,
                title: Some(row.title.clone()),
                agent: holder.map(agent_of),
                launch: holder.and_then(|headers| headers.launch.clone()),
                since: now_iso.to_owned(),
                noticed_at: now_iso.to_owned(),
                fired: None,
                fired_at: None,
                fired_for: None,
                feedback_fired: None,
                turn_started_at: None,
                seen: Some(true),
                failure: None,
                failed_at: None,
                listed: Some(true),
                paused: None,
                extra: Extra::new(),
            };
        if let Some((ws, item, repo, claimed)) =
            self.claim_of(state, &row.repo, row.number, row.branch.as_deref())
        {
            // a stack layer's PR keeps its own branch, so its entry follows that layer while the claim moves between layers
            return Ok(base(
                repo,
                row.branch.clone().unwrap_or(claimed),
                ws,
                Some(&item),
            ));
        }
        let Some(repo) = self.port.repo_of(&row.repo) else {
            return Err(NotEnrolled::Unregistered(row.repo.clone()));
        };
        let Some(branch) = row.branch.clone().filter(|right| !right.is_empty()) else {
            return Err(NotEnrolled::NoBranch);
        };
        let owner = self
            .port
            .holder(&repo, &branch, row.number)
            .map_err(NotEnrolled::HolderUnknown)?;
        let held = owner.as_ref().and_then(|other| state.workspaces.get(other));
        Ok(match (owner, held) {
            (Some(owner), Some(held)) => base(repo, branch, owner, Some(held)),
            _ => base(
                repo.clone(),
                branch,
                watch_workspace_name(&repo, row.number),
                None,
            ),
        })
    }

    /// Whether `entry`'s PR has a trigger waiting on this tick's rows that the watch can still deliver.
    fn has_pending(&self, entry: &WatchEntry, read: Option<&WatchRows>, gates: &Gates) -> bool {
        if entry.failure.is_some() {
            return false;
        }
        let Some(row) = read.and_then(|reply| row_of(reply, &entry.slug, entry.pr)) else {
            return false;
        };
        let armed = WatchEntry {
            fired: rearm_fired(
                entry.fired.as_ref(),
                row.ci.as_deref(),
                row.bot_threads,
                row.mergeable.as_deref(),
            )
            .or_else(|| entry.fired.clone()),
            ..entry.clone()
        };
        !triggers_for(&armed, row, &self.config.bots, &gates.of_row(row)).is_empty()
    }

    /// Remove each watched workspace that has idled past `watch.idle-minutes` with nothing unsaved, unless it is in view or any
    /// of its PRs (a stack's layers, several claims) is paused, listed or has a trigger waiting. Each workspace is removed once.
    fn reap(&mut self, read: Option<&WatchRows>, gates: &Gates) {
        let state = self.port.state();
        let mut by_workspace: BTreeMap<&str, Vec<&WatchEntry>> = BTreeMap::new();
        for err in state.watching.iter().flat_map(BTreeMap::values) {
            if self.holds_entry(&state, err) {
                by_workspace.entry(err.ws.as_str()).or_default().push(err);
            }
        }
        for (ws, entries) in by_workspace {
            let item = state.workspaces.get(ws);
            // a trigger waiting on this tick goes to the workspace as it is, so removing it first would only make fire recreate it
            if !actionable(&*self.port, item)
                || self.port.focused().as_deref() == Some(ws)
                || self.port.waits_on_checks(ws)
                // removal would drop what it registered to be woken by
                || item.is_some_and(|item| item.waits.is_some())
                // a revived workspace would not have the user's `--local-dir` grant
                || item.is_some_and(|item| item.local_dir)
                || entries.iter().any(|err| {
                    is_paused(err) || err.listed == Some(true) || self.has_pending(err, read, gates)
                })
            {
                continue;
            }
            let agent = self.port.agent(ws);
            if !idle_expired(
                agent.state.as_ref(),
                agent.at_ms,
                self.port.now(),
                self.config.idle_minutes,
            ) || self.port.open_proposals(ws) > 0
                || !self.port.clean(ws)
            {
                continue;
            }
            let refusal = self.port.remove(ws);
            let what = ("watch", "remove");
            let note = refusal.as_deref().map_or_else(
                || Note::done(what, "watched and idle past the limit"),
                |why| Note::idle(what, why),
            );
            self.port.record(&note.ws(ws));
            self.port.log(
                Level::INFO,
                &refusal.clone().unwrap_or_else(|| {
                    format!(
                        "removing {ws}: watched and idle for {}m",
                        self.config.idle_minutes
                    )
                }),
            );
            if refusal.is_none() {
                self.report.removed.push(ws.to_owned());
            }
        }
    }

    fn drop_key(&mut self, key: &str, why: &str) {
        self.port
            .record(&Note::done(("watch", "unwatch"), why).target(key));
        self.port.update(&mut |text| {
            if let Some(item) = text.watching.as_mut() {
                item.remove(key);
            }
        });
        self.report.dropped.push(key.to_owned());
    }

    fn settle(&mut self, key: &str, next: &dyn Fn(&WatchEntry) -> WatchEntry) {
        self.port.update(&mut |text| {
            if let Some(current) = text.watching.as_mut().and_then(|meta| meta.get_mut(key)) {
                *current = next(current);
            }
        });
    }

    /// Fire each entry's triggers, and drop entries whose PR left the list (closed or merged) or whose workspace moved to another
    /// branch. Returns the workspaces messaged.
    fn fire(&mut self, read: Option<&WatchRows>, gates: &Gates) -> BTreeSet<String> {
        let state = self.port.state();
        let pass = Pass {
            state: &state,
            read,
            gates,
        };
        let mut run = Run {
            respawns: 0,
            messaged: BTreeSet::new(),
        };
        for slot in state.watching.iter().flatten() {
            self.fire_entry(&pass, &mut run, slot);
        }
        run.messaged
    }

    /// One entry's whole decision: drop it, settle its bookkeeping, or deliver its triggers.
    fn fire_entry(&mut self, pass: &Pass<'_>, run: &mut Run, slot: (&String, &WatchEntry)) {
        let (key, entry) = slot;
        let Some(row) = self.visit(pass, slot) else {
            return;
        };
        let gone = ob_watch::causes_gone(
            row.mergeable.as_deref(),
            row.ci.as_deref(),
            &entry.slug,
            entry.pr,
        );
        if !gone.is_empty() {
            self.port.clear(&entry.ws, &gone);
        }
        let measured = self.measured(entry, row);
        let row = measured.as_ref().unwrap_or(row);
        let firing = Firing {
            key,
            entry,
            row,
            state: pass.state,
            item: pass.state.workspaces.get(&entry.ws),
        };
        let rearmed = self.rearm(&firing);
        let armed = self.baseline(key, rearmed, row);
        let gate = pass.gates.of_row(row);
        let triggers = triggers_for(&armed, row, &self.config.bots, &gate);
        let now = self.port.now();
        // nothing is left to send, so the failed task is moot; an UNKNOWN merge state may still be a conflict
        if triggers.is_empty()
            && entry.failure.is_some()
            && row.mergeable.as_deref() != Some("UNKNOWN")
        {
            self.settle(key, &|elem| WatchEntry {
                failure: None,
                failed_at: None,
                ..elem.clone()
            });
        }
        if triggers.is_empty() {
            self.record_gated((&armed, row), &gate, key);
            return;
        }
        if let Some(why) = self.held_back(&firing, &run.messaged, now) {
            self.record_held(entry, key, why);
            return;
        }
        if let Some(ws) = self.deliver(&firing, &triggers, now, &mut run.respawns) {
            run.messaged.insert(ws);
        }
    }

    /// The row with the files it conflicts in, when it conflicts and they can be measured.
    fn measured(&self, entry: &WatchEntry, row: &PrFacts) -> Option<PrFacts> {
        if row.mergeable.as_deref() != Some("CONFLICTING") {
            return None;
        }
        let head = row.head.as_deref()?;
        let files = self
            .port
            .conflict_files(&entry.repo, &entry.slug, entry.pr, head)?;

        Some(PrFacts {
            conflict_files: Some(files),
            ..row.clone()
        })
    }

    /// A conflict task sent without its files takes the first measurement as what it named.
    fn baseline(&mut self, key: &str, armed: WatchEntry, row: &PrFacts) -> WatchEntry {
        let unnamed = armed.fired.as_ref().is_some_and(|fired| {
            fired.conflict.is_some() && fired.conflict == row.head && fired.conflict_files.is_none()
        });
        if !unnamed || row.conflict_files.is_none() {
            return armed;
        }
        let named = |entry: &WatchEntry| WatchEntry {
            fired: entry.fired.clone().map(|fired| WatchFired {
                conflict_files: row.conflict_files.clone(),
                ..fired
            }),
            ..entry.clone()
        };
        self.settle(key, &named);

        named(&armed)
    }

    /// Say so when only the gate holds a task back.
    fn record_gated(&self, (armed, row): (&WatchEntry, &PrFacts), gate: &TriggerGate, key: &str) {
        let open = TriggerGate {
            draft: DraftHold::Open,
            main_failing: Vec::new(),
        };
        if triggers_for(armed, row, &self.config.bots, &open).is_empty() {
            return;
        }
        let why = if gate.draft == DraftHold::Open {
            "held while the default branch is red"
        } else {
            "held while the PR is a draft"
        };
        self.record_held(armed, key, why);
    }

    /// What the pass left unwatched, or that it found nothing to do.
    fn record_pass(&self) {
        let report = &self.report;
        for (key, why) in &report.not_watched {
            self.port
                .record(&Note::idle(("watch", "not-watched"), why).target(key));
        }
        let acted = !report.enrolled.is_empty()
            || !report.removed.is_empty()
            || !report.fired.is_empty()
            || !report.dropped.is_empty()
            || !report.nudge.nudged.is_empty();
        if !acted {
            let why = report
                .error
                .as_deref()
                .unwrap_or("nothing to enroll, send or remove");
            self.port.record(&Note::idle(("watch", "scan"), why));
        }
    }

    /// Report each entry whose last task never arrived: the list holds it, but nobody is working on it.
    fn report_undelivered(&mut self) {
        let state = self.port.state();
        for (key, entry) in state.watching.iter().flatten() {
            if let Some(failure) = entry.failure.as_deref().filter(|_| !is_paused(entry)) {
                self.report.not_watched.push((
                    key.clone(),
                    format!("its task was not delivered: {failure}"),
                ));
            }
        }
    }

    /// Drop the entry when its workspace left its branch or its PR is gone, mark it seen, and return its row unless it is
    /// unread or paused.
    fn visit<'rows>(
        &mut self,
        pass: &Pass<'rows>,
        slot: (&String, &WatchEntry),
    ) -> Option<&'rows PrFacts> {
        let (key, entry) = slot;
        let item = pass.state.workspaces.get(&entry.ws);
        if item.is_some() && !self.holds_entry(pass.state, entry) {
            self.drop_key(key, "the workspace moved off the branch");
            return None;
        }
        let read = pass.read?;
        let Some(row) = row_of(read, &entry.slug, entry.pr) else {
            // a PR the list never showed (not yours, or another org) cannot be read from it, so only a PR it listed before counts as gone
            if entry.seen == Some(true) && read.complete && read.covers(&entry.slug) {
                self.drop_key(key, "the PR is no longer open");
                self.port
                    .clear(&entry.ws, &ob_watch::causes_closed(&entry.slug, entry.pr));
            }
            return None;
        };
        if entry.seen != Some(true) {
            self.settle(key, &|elem| WatchEntry {
                seen: Some(true),
                ..elem.clone()
            });
        }
        (!is_paused(entry)).then_some(row)
    }

    /// The entry with its fired marks re-armed for the row's CI and bot threads, stored when they changed.
    fn rearm(&mut self, firing: &Firing<'_>) -> WatchEntry {
        let Firing {
            key, entry, row, ..
        } = *firing;
        let rearmed = rearm_fired(
            entry.fired.as_ref(),
            row.ci.as_deref(),
            row.bot_threads,
            row.mergeable.as_deref(),
        );
        if rearmed.is_some() {
            let (ci, threads, mergeable) = (row.ci.clone(), row.bot_threads, row.mergeable.clone());
            self.settle(key, &|elem| WatchEntry {
                fired: Some(
                    rearm_fired(
                        elem.fired.as_ref(),
                        ci.as_deref(),
                        threads,
                        mergeable.as_deref(),
                    )
                    .unwrap_or_else(|| WatchFired {
                        ci: None,
                        conflict: None,
                        conflict_files: None,
                        threads: None,
                        ci_rearmed: None,
                        retarget: None,
                        extra: Extra::new(),
                    }),
                ),
                ..elem.clone()
            });
        }
        WatchEntry {
            fired: rearmed.or_else(|| entry.fired.clone()),
            ..entry.clone()
        }
    }

    /// Whether this entry waits for a later tick: nothing armed, its workspace already messaged, a retry not due, or an agent
    /// that is not resting.
    fn held_back(
        &self,
        firing: &Firing<'_>,
        messaged: &BTreeSet<String>,
        now: u64,
    ) -> Option<&'static str> {
        let Firing { entry, item, .. } = *firing;
        // an agent the last fire started may not be up yet, so it counts as up until AGENT_START_GRACE_MS has passed
        let just_fired = entry
            .fired_at
            .as_deref()
            .and_then(parse_utc)
            .is_some_and(|at| {
                i128::from(now).saturating_sub(i128::from(at)) < i128::from(AGENT_START_GRACE_MS)
            });
        let agent_up = just_fired || self.port.has_agent_up(&entry.ws);
        // a removed workspace comes back, a frozen or departing one waits, and a running or asking agent finishes first; one
        // with no agent up has nothing to finish. One task per workspace per tick: a second PR's triggers stay armed for the
        // next tick, once the agent rests again
        if messaged.contains(&entry.ws) {
            return Some("the workspace already got a task this pass");
        }
        if retry_held(entry, now) {
            return Some("waiting to retry a failed delivery");
        }
        let item = item?;
        if !takes_tasks(&*self.port, item) {
            return Some(
                "the workspace takes no tasks: a review, being removed, paused or iceboxed",
            );
        }
        (agent_up && !is_resting(self.port.agent(&entry.ws).state.as_ref()))
            .then_some("the agent is busy")
    }

    fn record_held(&self, entry: &WatchEntry, key: &str, why: &str) {
        self.port.record(
            &Note::idle(("watch", "deliver"), why)
                .ws(&entry.ws)
                .repo(&entry.repo)
                .target(key),
        );
    }

    /// Send the task for the armed triggers and record the outcome; the workspace messaged, or none when the entry moved to
    /// the workspace that holds its PR or the tick's respawns are spent.
    fn deliver(
        &mut self,
        firing: &Firing<'_>,
        triggers: &[Trigger],
        now: u64,
        respawns: &mut usize,
    ) -> Option<String> {
        let Firing {
            key,
            entry,
            row,
            state,
            item,
        } = *firing;
        let owner = if item.is_some() {
            None
        } else {
            match self.port.holder(&entry.repo, &entry.branch, entry.pr) {
                Ok(owner) => owner,
                Err(err) => {
                    let why = format!("could not tell which workspace holds it: {err}");
                    self.record_held(entry, key, &why);
                    self.port.log(Level::INFO, &format!("{key}: {why}"));
                    return None;
                }
            }
        };
        // checkout refuses a PR another workspace holds, so recreating this one would fail on every retry
        if let Some(owner) = owner {
            let moved = state.workspaces.get(&owner).map(agent_of);
            self.settle(key, &|elem| WatchEntry {
                failure: None,
                failed_at: None,
                ws: owner.clone(),
                agent: moved.clone(),
                ..elem.clone()
            });
            self.port.record(
                &Note::done(("watch", "reassign"), "another workspace holds the PR")
                    .ws(&owner)
                    .repo(&entry.repo)
                    .target(key),
            );
            return None;
        }
        // creating a workspace is costly: the rest wait for the next tick
        if item.is_none() {
            if *respawns >= MAX_RESPAWNS_PER_TICK {
                self.record_held(
                    entry,
                    key,
                    "this pass recreated as many workspaces as it may",
                );
                return None;
            }
            *respawns = respawns.saturating_add(1);
        }
        let prompt = self.task_for(triggers, row, layer_of(state, entry).as_ref());
        let now_iso = iso_ms(now);
        let causes = ob_watch::causes_of_triggers(triggers, &entry.slug, entry.pr);
        let (level, outcome) = match self.port.deliver(entry, &prompt, &causes) {
            Ok(outcome) => {
                self.settle(key, &|elem| marked(elem, triggers, &now_iso, row));
                (Level::INFO, outcome)
            }
            Err(failure) => {
                self.settle(key, &|elem| {
                    mark_failed(elem, &failure.to_string(), &now_iso)
                });
                let said = format!(
                    "failed: {failure}; retrying after {}m",
                    WATCH_RETRY_MS / 60_000
                );
                (Level::WARN, said)
            }
        };
        self.port.log(level, &format!("{key}: {outcome}"));
        let asked = causes
            .iter()
            .map(|cause| cause_word(cause.kind))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ");
        let why = format!("{asked}: {outcome}");
        let what = ("watch", "deliver");
        let note = match level {
            Level::WARN => Note::failed(what, &why),
            _ => Note::done(what, &why),
        };
        self.port
            .record(&note.ws(&entry.ws).repo(&entry.repo).target(key));
        self.report.fired.push(Fired {
            key: key.to_owned(),
            prompt,
            outcome,
        });
        Some(entry.ws.clone())
    }
}

/// What one `fire` pass reads from.
struct Pass<'a> {
    state: &'a State,
    read: Option<&'a WatchRows>,
    gates: &'a Gates,
}

/// What one `fire` pass has done so far.
struct Run {
    respawns: usize,
    messaged: BTreeSet<String>,
}

/// One watched entry against its row of the @prs list.
#[derive(Clone, Copy)]
struct Firing<'a> {
    key: &'a str,
    entry: &'a WatchEntry,
    row: &'a PrFacts,
    state: &'a State,
    item: Option<&'a Workspace>,
}

/// Why a listed PR cannot be watched yet.
enum NotEnrolled {
    Unregistered(String),
    NoBranch,
    HolderUnknown(String),
}

impl std::fmt::Display for NotEnrolled {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unregistered(repo) => write!(
                out,
                "{repo} is not registered (overbridge repo add), so no workspace can be made for it"
            ),
            Self::NoBranch => {
                out.write_str("its head branch is not on the list yet. The next refresh reads it")
            }
            Self::HolderUnknown(err) => {
                write!(out, "could not tell which workspace holds it: {err}")
            }
        }
    }
}

/// One watch tick: enroll finished workspaces, remove idle ones, then fire triggers from the @prs list.
pub fn watch_tick<Param: WatchPort>(port: &mut Param) -> WatchReport {
    let config = port.config();
    let mut tick = Tick {
        port,
        config,
        report: WatchReport::default(),
    };
    if !tick.config.enabled {
        return tick.report;
    }
    if tick.port.state().watch_since.is_none() {
        let since = tick.port.now();
        tick.port.update(&mut |text| {
            text.watch_since.get_or_insert(since);
        });
    }
    let read = tick.port.rows();
    if let Some(reply) = &read {
        let state = tick.port.state();
        tick.enroll(&state, reply);
        let state = tick.port.state();
        tick.enroll_listed(&state, reply);
    } else {
        tick.report.error = Some(
            "the @prs list is older than 15 minutes or failed to refresh. Nothing was read, so no PR was enrolled or checked".into(),
        );
    }
    let gates = Gates::of(&*tick.port, read.as_ref(), &tick.config);
    tick.reap(read.as_ref(), &gates);
    let messaged = tick.fire(read.as_ref(), &gates);
    tick.report_undelivered();
    if let Some(reply) = &read {
        let input = NudgeInput {
            rows: reply,
            config: &tick.config,
            sent: &messaged,
            tick_red: Some(&gates.red),
        };
        nudge_tick(tick.port, &input, &mut tick.report.nudge);
    }
    tick.record_pass();
    tick.report
}
