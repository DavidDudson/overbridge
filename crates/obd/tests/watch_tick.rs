//! The watch tick over a fake `WatchPort`: what it enrolls, fires, removes and nudges, and that it fires nothing twice.
use std::cell::RefCell;
use std::collections::BTreeMap;

use ob_automation::{AutomationSection, Log, Note, Outcome, Query};
use ob_machine::pass;
use ob_proto::agent::AgentState;
use ob_proto::state::{State, WatchEntry, Workspace};
use ob_watch::{MainBreak, PrFacts, WatchConfig};
use obd::watch_nudge::StackLayer;
use obd::watch_tick::{
    AgentInfo, HeldContext, WatchActs, WatchAgents, WatchGit, WatchJournal, WatchPrs, WatchReport,
    WatchRepos, WatchRows, WatchStore, WsCache, watch_tick,
};
use serde_json::{Value, json};
use tracing::Level;

/// 2026-12-01T00:00:00Z
const T0: u64 = 1_796_083_200_000;
const HOUR: u64 = 3_600_000;

struct Fake {
    state: State,
    rows: Option<WatchRows>,
    agents: BTreeMap<String, AgentInfo>,
    config: WatchConfig,
    now: u64,
    clean: bool,
    delivered: Vec<(String, String)>,
    nudged: Vec<(String, String)>,
    labels: Vec<String>,
    causes: Vec<ob_watch::Cause>,
    cleared: Vec<String>,
    conflicts: Option<Vec<String>>,
    removed: Vec<String>,
    fail_delivery: Option<String>,
    warned: RefCell<Vec<String>>,
    red: BTreeMap<String, MainBreak>,
    holder: Result<Option<String>, String>,
    meta: tempfile::TempDir,
}

impl WatchJournal for Fake {
    fn record(&self, note: &Note<'_>) {
        Log::new(self.meta.path(), AutomationSection::default()).note(note);
    }
}

/// The automation log's entries for `action`: outcome and reason, newest first.
fn noted(file: &Fake, action: &str) -> Vec<(Outcome, String)> {
    let query = Query {
        action: Some(action.to_owned()),
        ..Query::default()
    };

    Log::new(file.meta.path(), AutomationSection::default())
        .page(&query)
        .entries
        .into_iter()
        .map(|entry| (entry.outcome, entry.reason))
        .collect()
}

impl WatchStore for Fake {
    fn config(&self) -> WatchConfig {
        self.config.clone()
    }
    fn state(&self) -> State {
        self.state.clone()
    }
    fn update(&mut self, change: &mut dyn FnMut(&mut State)) {
        change(&mut self.state);
    }
    fn now(&self) -> u64 {
        self.now
    }
    fn log(&self, level: Level, line: &str) {
        if level == Level::WARN {
            self.warned.borrow_mut().push(line.to_owned());
        }
    }
}

impl WatchPrs for Fake {
    fn rows(&self) -> Option<WatchRows> {
        self.rows.clone()
    }
    fn context(&self, _slug: &str, _pr: u64) -> Option<HeldContext> {
        None
    }
    fn main_red(&self, _slugs: &[String]) -> BTreeMap<String, MainBreak> {
        self.red.clone()
    }
    fn cache(&self, _ws: &str) -> WsCache {
        WsCache {
            prs_open: Some(true),
            merged: false,
            title: None,
        }
    }
    fn open_proposals(&self, _ws: &str) -> u64 {
        0
    }
}

impl WatchGit for Fake {
    fn conflict_files(&self, _repo: &str, _base: Option<&str>, _head: &str) -> Option<Vec<String>> {
        self.conflicts.clone()
    }
}

impl WatchAgents for Fake {
    fn agent(&self, ws: &str) -> AgentInfo {
        self.agents.get(ws).cloned().unwrap_or_default()
    }
    fn clean(&self, _ws: &str) -> bool {
        self.clean
    }
    fn has_agent_up(&self, _ws: &str) -> bool {
        true
    }
    fn waits_on_checks(&self, _ws: &str) -> bool {
        false
    }
    fn focused(&self) -> Option<String> {
        None
    }
}

impl WatchRepos for Fake {
    fn slug(&self, repo: &str) -> Option<String> {
        Some(format!("acme/{repo}"))
    }
    fn repo_of(&self, slug: &str) -> Option<String> {
        slug.split('/').nth(1).map(str::to_owned)
    }
    fn layers(&self, _repo: &str, _branch: &str) -> Vec<String> {
        Vec::new()
    }
    fn stack_layers(&self, _repo: &str, _branch: &str) -> Option<Vec<StackLayer>> {
        None
    }
    fn holder(&self, _repo: &str, _branch: &str, _pr: u64) -> Result<Option<String>, String> {
        self.holder.clone()
    }
}

impl WatchActs for Fake {
    fn is_removing(&self, item: &Workspace) -> bool {
        item.removing.is_some()
    }
    fn remove(&mut self, ws: &str) -> Option<String> {
        self.removed.push(ws.to_owned());
        None
    }
    fn deliver(
        &mut self,
        entry: &WatchEntry,
        prompt: &str,
        causes: &[ob_watch::Cause],
    ) -> Result<String, pass::Failure> {
        if let Some(err) = &self.fail_delivery {
            return Err(err.clone().into());
        }
        self.delivered.push((entry.ws.clone(), prompt.to_owned()));
        self.causes.extend_from_slice(causes);
        Ok("sent".into())
    }
    fn clear(&mut self, _ws: &str, gone: &[ob_watch::Cause]) {
        self.cleared.extend(gone.iter().map(ob_watch::Cause::group));
    }
    fn nudge(
        &mut self,
        ws: &str,
        (prompt, label): (&str, &ob_watch::NudgeLabel),
        causes: &[ob_watch::Cause],
    ) -> Result<(), pass::Failure> {
        self.labels.push(label.summary.clone());
        self.causes.extend_from_slice(causes);
        self.nudged.push((ws.to_owned(), prompt.to_owned()));
        Ok(())
    }
}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn state(extra: Value) -> Res<State> {
    let mut value = json!({
        "version": 1,
        "watchSince": T0,
        "workspaces": { "ws1": { "created": "2026-12-01T00:00:00.000Z", "repos": { "app": { "branch": "feat/1-x", "pr": 7 } } } },
    });
    if let (Value::Object(target), Value::Object(fields)) = (&mut value, extra) {
        target.extend(fields);
    }
    Ok(serde_json::from_value(value)?)
}

fn row(over: Value) -> Res<PrFacts> {
    let mut value = json!({
        "repo": "acme/app", "number": 7, "title": "x", "url": "https://github.com/acme/app/pull/7",
        "branch": "feat/1-x", "mergeable": "MERGEABLE", "ci": "success", "head": "h1", "updatedAt": "2026-12-01T00:00:00.000Z",
    });
    if let (Value::Object(target), Value::Object(fields)) = (&mut value, over) {
        target.extend(fields);
    }
    Ok(serde_json::from_value(value)?)
}

fn watching(over: Value) -> Value {
    let mut err = json!({
        "repo": "app", "slug": "acme/app", "branch": "feat/1-x", "pr": 7, "ws": "ws1",
        "since": "2026-12-01T00:00:00.000Z", "noticedAt": "2026-12-01T00:00:00.000Z", "seen": true,
    });
    if let (Value::Object(target), Value::Object(fields)) = (&mut err, over) {
        target.extend(fields);
    }
    json!({ "watching": { "acme/app#7": err } })
}

#[expect(clippy::expect_used, reason = "a fixture without a folder cannot run")]
fn fake(state: State, rows: Vec<PrFacts>) -> Fake {
    Fake {
        state,
        rows: Some(WatchRows {
            rows,
            complete: true,
            owners: Vec::new(),
        }),
        agents: BTreeMap::from([(
            "ws1".to_owned(),
            AgentInfo {
                state: Some(AgentState::Done),
                at_ms: Some(T0 + 30 * 60_000),
                turn_start_ms: Some(T0 + 20 * 60_000),
            },
        )]),
        config: WatchConfig::from_json(&json!({})),
        now: T0 + HOUR,
        clean: true,
        delivered: Vec::new(),
        nudged: Vec::new(),
        labels: Vec::new(),
        causes: Vec::new(),
        cleared: Vec::new(),
        conflicts: None,
        removed: Vec::new(),
        fail_delivery: None,
        warned: RefCell::default(),
        red: BTreeMap::new(),
        holder: Ok(None),
        meta: tempfile::tempdir().expect("tmp"),
    }
}

fn tick(file: &mut Fake) -> WatchReport {
    watch_tick(file)
}

#[test]
fn a_workspace_that_stopped_after_the_watch_began_is_enrolled_once() -> Res<()> {
    let mut file = fake(state(json!({}))?, vec![row(json!({}))?]);
    file.agents.get_mut("ws1").unwrap().at_ms = Some(T0 + 90 * 60_000);
    file.now = T0 + 2 * HOUR;

    assert_eq!(
        tick(&mut file).enrolled,
        vec!["acme/app#7".to_owned()],
        "a workspace that stopped after the watch began is enrolled once, check 1"
    );
    let entry = &file.state.watching.as_ref().unwrap()["acme/app#7"];
    assert_eq!(
        (
            entry.ws.as_str(),
            entry.branch.as_str(),
            entry.noticed_at.as_str()
        ),
        ("ws1", "feat/1-x", "2026-12-01T00:20:00.000Z"),
        "a workspace that stopped after the watch began is enrolled once, check 2"
    );
    assert_eq!(
        tick(&mut file).enrolled,
        Vec::<String>::new(),
        "a workspace that stopped after the watch began is enrolled once, check 3"
    );
    Ok(())
}

#[test]
fn an_agent_that_stopped_before_the_watch_began_is_only_watched_as_listed() -> Res<()> {
    let mut file = fake(
        state(json!({ "watchSince": T0 + 2 * HOUR }))?,
        vec![row(json!({}))?],
    );

    assert_eq!(
        tick(&mut file).enrolled,
        vec!["acme/app#7".to_owned()],
        "an agent that stopped before the watch began is only watched as listed, check 1"
    );
    assert_eq!(
        file.state.watching.as_ref().unwrap()["acme/app#7"].listed,
        Some(true),
        "an agent that stopped before the watch began is only watched as listed, check 2"
    );
    Ok(())
}

#[test]
fn a_pr_is_not_enrolled_while_the_holder_lookup_fails() -> Res<()> {
    let mut file = fake(
        state(json!({ "watchSince": T0 + 2 * HOUR }))?,
        vec![row(
            json!({ "number": 9, "branch": "feat/9-y", "url": "https://github.com/acme/app/pull/9" }),
        )?],
    );
    file.holder = Err("took longer than 60s".into());

    let report = tick(&mut file);

    assert_eq!(
        report.enrolled,
        Vec::<String>::new(),
        "a pr is not enrolled while the holder lookup fails, check 1"
    );
    assert_eq!(
        report.not_watched,
        vec![(
            "acme/app#9".to_owned(),
            "could not tell which workspace holds it: took longer than 60s".to_owned()
        )],
        "a pr is not enrolled while the holder lookup fails, check 2"
    );
    file.holder = Ok(None);
    assert_eq!(
        tick(&mut file).enrolled,
        vec!["acme/app#9".to_owned()],
        "a pr is not enrolled while the holder lookup fails, check 3"
    );
    Ok(())
}

#[test]
fn a_conflict_is_sent_to_merge_main_once_per_head() -> Res<()> {
    let mut file = fake(
        state(watching(json!({})))?,
        vec![row(json!({ "mergeable": "CONFLICTING" }))?],
    );

    let first = tick(&mut file);
    assert_eq!(
        file.delivered.len(),
        1,
        "a conflict is sent to merge main once per head, check 1"
    );
    assert!(
        file.delivered[0]
            .1
            .starts_with("/merge-main (overbridge watch: merge conflict"),
        "{}",
        file.delivered[0].1
    );
    assert_eq!(
        first.fired[0].outcome, "sent",
        "a conflict is sent to merge main once per head, check 2"
    );

    tick(&mut file);
    assert_eq!(
        file.delivered.len(),
        1,
        "a conflict is sent to merge main once per head, check 3"
    );

    file.rows.as_mut().unwrap().rows[0].head = Some("h2".into());
    tick(&mut file);
    assert_eq!(
        file.delivered.len(),
        2,
        "a conflict is sent to merge main once per head, check 4"
    );
    Ok(())
}

#[test]
fn identical_scans_that_find_nothing_make_one_no_op_entry() -> Res<()> {
    let mut file = fake(state(watching(json!({})))?, vec![row(json!({}))?]);
    file.now = T0 + 31 * 60_000;

    tick(&mut file);
    tick(&mut file);

    assert_eq!(
        noted(&file, "scan"),
        [(
            Outcome::NoOp,
            "nothing to enroll, send or remove".to_owned()
        )]
    );
    Ok(())
}

#[test]
fn a_busy_agent_finishes_before_it_is_told() -> Res<()> {
    let mut file = fake(
        state(watching(json!({})))?,
        vec![row(json!({ "mergeable": "CONFLICTING" }))?],
    );
    file.agents.get_mut("ws1").unwrap().state = Some(AgentState::Busy);

    tick(&mut file);
    assert_eq!(
        file.delivered.len(),
        0,
        "a busy agent finishes before it is told, check 1"
    );
    assert_eq!(
        noted(&file, "deliver"),
        [(Outcome::NoOp, "the agent is busy".to_owned())]
    );

    file.agents.get_mut("ws1").unwrap().state = Some(AgentState::Done);
    tick(&mut file);
    assert_eq!(
        file.delivered.len(),
        1,
        "a busy agent finishes before it is told, check 2"
    );
    Ok(())
}

#[test]
fn a_failed_delivery_is_recorded_and_held_back_until_the_retry_time() -> Res<()> {
    let mut file = fake(
        state(watching(json!({})))?,
        vec![row(json!({ "mergeable": "CONFLICTING" }))?],
    );
    file.fail_delivery = Some("no tab".into());

    let report = tick(&mut file);
    assert_eq!(
        report.fired[0].outcome, "failed: no tab; retrying after 30m",
        "a failed delivery is recorded and held back until the retry time, check 1"
    );
    assert_eq!(
        *file.warned.borrow(),
        ["acme/app#7: failed: no tab; retrying after 30m"],
        "a failed delivery is logged at warn"
    );
    assert_eq!(
        noted(&file, "deliver"),
        [(
            Outcome::Failed,
            "merge conflict: failed: no tab; retrying after 30m".to_owned()
        )]
    );
    assert_eq!(
        file.state.watching.as_ref().unwrap()["acme/app#7"]
            .failure
            .as_deref(),
        Some("no tab"),
        "a failed delivery is recorded and held back until the retry time, check 2"
    );

    file.fail_delivery = None;
    file.now += 60_000;
    let held = tick(&mut file);
    assert_eq!(
        held.not_watched,
        vec![(
            "acme/app#7".to_owned(),
            "its task was not delivered: no tab".to_owned()
        )],
        "a failed delivery is reported until a later one arrives"
    );
    assert_eq!(
        file.delivered.len(),
        0,
        "a failed delivery is recorded and held back until the retry time, check 3"
    );

    file.now += 30 * 60_000;
    tick(&mut file);
    assert_eq!(
        file.delivered.len(),
        1,
        "a failed delivery is recorded and held back until the retry time, check 4"
    );
    Ok(())
}

#[test]
fn a_failed_delivery_is_forgotten_once_nothing_is_left_to_send() -> Res<()> {
    let mut file = fake(
        state(watching(json!({
            "failure": "no tab", "failedAt": "2026-12-01T00:00:00.000Z",
        })))?,
        vec![row(json!({ "mergeable": "MERGEABLE" }))?],
    );

    let report = tick(&mut file);

    assert_eq!(report.not_watched, Vec::<(String, String)>::new());
    assert_eq!(
        file.state.watching.as_ref().unwrap()["acme/app#7"].failure,
        None
    );
    Ok(())
}

#[test]
fn a_stale_pr_list_fires_and_drops_nothing() -> Res<()> {
    let mut file = fake(state(watching(json!({})))?, vec![]);
    file.rows = None;

    let report = tick(&mut file);
    assert_eq!(
        (file.delivered.len(), report.dropped.len()),
        (0, 0),
        "a stale pr list fires and drops nothing, check 1"
    );
    assert!(
        report.error.is_some(),
        "a stale pr list fires and drops nothing, check 2"
    );
    Ok(())
}

#[test]
fn a_pr_that_left_the_list_is_dropped() -> Res<()> {
    let mut file = fake(state(watching(json!({})))?, vec![]);

    assert_eq!(
        tick(&mut file).dropped,
        vec!["acme/app#7".to_owned()],
        "a pr that left the list is dropped, check 1"
    );
    assert!(
        file.state.watching.as_ref().unwrap().is_empty(),
        "a pr that left the list is dropped, check 2"
    );
    Ok(())
}

#[test]
fn a_paused_pr_is_never_told_anything() -> Res<()> {
    let mut file = fake(
        state(watching(json!({ "paused": "2026-12-01T00:00:00.000Z" })))?,
        vec![row(json!({ "mergeable": "CONFLICTING" }))?],
    );

    tick(&mut file);
    assert_eq!(
        file.delivered.len(),
        0,
        "a paused pr is never told anything, check 1"
    );
    Ok(())
}

#[test]
fn an_idle_watched_workspace_is_removed_after_the_idle_limit_only() -> Res<()> {
    let mut file = fake(state(watching(json!({})))?, vec![row(json!({}))?]);
    file.now = T0 + 30 * 60_000 + 9 * 60_000;
    assert_eq!(
        tick(&mut file).removed,
        Vec::<String>::new(),
        "an idle watched workspace is removed after the idle limit only, check 1"
    );

    file.now = T0 + 30 * 60_000 + 10 * 60_000;
    assert_eq!(
        tick(&mut file).removed,
        vec!["ws1".to_owned()],
        "an idle watched workspace is removed after the idle limit only, check 2"
    );
    assert_eq!(
        file.removed,
        vec!["ws1".to_owned()],
        "an idle watched workspace is removed after the idle limit only, check 3"
    );
    assert_eq!(
        noted(&file, "remove"),
        [(Outcome::Done, "watched and idle past the limit".to_owned())]
    );
    Ok(())
}

#[test]
fn an_idle_workspace_with_a_wait_is_not_removed() -> Res<()> {
    let mut extra = watching(json!({}));
    extra["workspaces"] = json!({ "ws1": {
        "created": "2026-12-01T00:00:00.000Z",
        "repos": { "app": { "branch": "feat/1-x", "pr": 7 } },
        "waits": [{ "kind": "after", "since": "x", "at": 1 }],
    } });
    let mut file = fake(state(extra)?, vec![row(json!({}))?]);
    file.now = T0 + 5 * HOUR;

    assert_eq!(tick(&mut file).removed, Vec::<String>::new());
    Ok(())
}

#[rstest::rstest]
#[case::local_dir("localDir", json!(true))]
#[case::overrides("overrides", json!({ "agent.auto-merge": false }))]
fn an_idle_workspace_holding_a_user_grant_is_not_removed(
    #[case] key: &str,
    #[case] value: Value,
) -> Res<()> {
    let mut extra = watching(json!({}));
    extra["workspaces"] = json!({ "ws1": {
        "created": "2026-12-01T00:00:00.000Z",
        "repos": { "app": { "branch": "feat/1-x", "pr": 7 } },
    } });
    extra["workspaces"]["ws1"][key] = value;
    let mut file = fake(state(extra)?, vec![row(json!({}))?]);
    file.now = T0 + 5 * HOUR;

    assert_eq!(tick(&mut file).removed, Vec::<String>::new());
    Ok(())
}

#[test]
fn a_workspace_with_unsaved_work_or_a_trigger_waiting_stays() -> Res<()> {
    let mut file = fake(state(watching(json!({})))?, vec![row(json!({}))?]);
    file.now = T0 + 5 * HOUR;
    file.clean = false;
    assert_eq!(
        tick(&mut file).removed,
        Vec::<String>::new(),
        "a workspace with unsaved work or a trigger waiting stays, check 1"
    );

    file.clean = true;
    file.rows.as_mut().unwrap().rows[0].mergeable = Some("CONFLICTING".into());
    assert_eq!(
        tick(&mut file).removed,
        Vec::<String>::new(),
        "a workspace with unsaved work or a trigger waiting stays, check 2"
    );
    Ok(())
}

#[test]
fn an_idle_workspace_with_a_failing_pr_is_nudged_once_per_cooldown() -> Res<()> {
    let mut file = fake(
        state(watching(
            json!({ "fired": { "ci": "h1" }, "firedAt": "2026-12-01T00:00:00.000Z" }),
        ))?,
        vec![row(
            json!({ "ci": "failure", "failing": ["lint"], "head": "h1" }),
        )?],
    );
    file.now = T0 + 2 * HOUR;

    let report = tick(&mut file);
    assert_eq!(
        file.nudged.len(),
        1,
        "an idle workspace with a failing pr is nudged once per cooldown, check 1"
    );
    assert_eq!(
        file.causes,
        [ob_watch::Cause {
            kind: ob_watch::CauseKind::Ci,
            repo: "acme/app".into(),
            pr: 7,
            head: None,
        }],
        "the nudge says what it is about"
    );
    assert_eq!(
        file.labels,
        ["Nudge 1 of 3: lint"],
        "the inbox names the nudge"
    );
    assert_eq!(
        file.nudged[0].0, "ws1",
        "an idle workspace with a failing pr is nudged once per cooldown, check 2"
    );
    assert_eq!(
        report.nudge.nudged[0].key, "ws1:acme/app#7",
        "an idle workspace with a failing pr is nudged once per cooldown, check 3"
    );

    file.now += 60_000;
    tick(&mut file);
    assert_eq!(
        file.nudged.len(),
        1,
        "an idle workspace with a failing pr is nudged once per cooldown, check 4"
    );
    Ok(())
}

#[test]
fn a_record_flagged_without_a_reason_is_given_one() -> Res<()> {
    let mut file = fake(
        state(watching(
            json!({ "fired": { "ci": "h1" }, "firedAt": "2026-12-01T00:00:00.000Z" }),
        ))?,
        vec![row(
            json!({ "ci": "failure", "failing": ["lint"], "head": "h1" }),
        )?],
    );
    file.now = T0 + 2 * HOUR;
    tick(&mut file);
    for record in file.state.nudges.iter_mut().flat_map(BTreeMap::values_mut) {
        record.flagged = Some("2026-12-01T00:00:00.000Z".to_owned());
        record.about = None;
    }

    tick(&mut file);

    let about: Vec<_> = file
        .state
        .nudges
        .iter()
        .flat_map(BTreeMap::values)
        .map(|record| record.about.as_deref())
        .collect();
    assert_eq!(about, [Some("lint")]);
    Ok(())
}

/// The state of one watched PR whose workspace is iceboxed for `reason`.
fn iceboxed(reason: &str, entry: Value) -> Res<State> {
    let mut extra = watching(entry);

    if let Value::Object(fields) = &mut extra {
        fields.insert(
            "workspaces".to_owned(),
            json!({ "ws1": {
                "repos": { "app": { "branch": "feat/1-x", "pr": 7 } },
                "iceboxed": { "since": "2026-12-01T00:00:00.000Z", "reason": reason },
            } }),
        );
    }
    state(extra)
}

#[test]
fn a_task_and_a_flagged_nudge_reach_an_iceboxed_workspace_unless_it_is_frozen() -> Res<()> {
    // reason, watch.nudge-thaw, tasks sent, nudges sent
    for (reason, flag, tasks, nudges) in [
        ("blocked", true, 1, 1),
        ("blocked", false, 1, 0),
        ("frozen", true, 0, 0),
    ] {
        let mut conflicted = fake(
            iceboxed(reason, json!({}))?,
            vec![row(json!({ "mergeable": "CONFLICTING" }))?],
        );
        let mut failing = fake(
            iceboxed(
                reason,
                json!({ "fired": { "ci": "h1" }, "firedAt": "2026-12-01T00:00:00.000Z" }),
            )?,
            vec![row(
                json!({ "ci": "failure", "failing": ["lint"], "head": "h1" }),
            )?],
        );
        failing.config = WatchConfig::from_json(&json!({ "nudgeThaw": flag }));
        failing.now = T0 + 2 * HOUR;

        tick(&mut conflicted);
        tick(&mut failing);

        assert_eq!(
            (conflicted.delivered.len(), failing.nudged.len()),
            (tasks, nudges),
            "{reason}, nudge-thaw {flag}"
        );
    }
    Ok(())
}

#[test]
fn a_main_fix_stays_with_its_owner_while_a_nudge_can_reach_it() -> Res<()> {
    let repos = json!({ "app": { "branch": "fix/main" } });
    let frozen = json!({ "since": "2026-12-01T00:00:00.000Z", "reason": "frozen" });
    for (owner, want) in [
        (json!({ "repos": repos }), "ws9"),
        (json!({ "repos": repos, "iceboxed": frozen }), "ws1"),
        (json!(null), "ws1"),
    ] {
        let mut workspaces =
            json!({ "ws1": { "repos": { "app": { "branch": "feat/1-x", "pr": 7 } } } });
        if let (Value::Object(all), false) = (&mut workspaces, owner.is_null()) {
            all.insert("ws9".to_owned(), owner.clone());
        }
        let mut file = fake(
            state(json!({ "workspaces": workspaces, "mainFix": { "acme/app": "ws9" } }))?,
            vec![row(json!({ "ci": "failure", "failing": ["lint"] }))?],
        );
        file.red = BTreeMap::from([(
            "acme/app".to_owned(),
            MainBreak {
                branch: "main".to_owned(),
                failing: vec!["lint".to_owned()],
            },
        )]);

        tick(&mut file);

        let kept = file.state.main_fix.unwrap_or_default();
        assert_eq!(
            kept.get("acme/app").map(String::as_str),
            Some(want),
            "{owner}"
        );
    }
    Ok(())
}

/// 2026-12-15T00:00:00Z, the time the fixtures record a fire at.
const FIXTURE_NOW: u64 = 1_797_292_800_000;

/// Every recorded trigger case, run through the whole tick: it sends a task exactly when the TypeScript rules found a trigger,
/// and leaves the entry as `markFired` recorded.
#[test]
fn the_recorded_trigger_cases_fire_through_a_whole_tick() {
    let cases: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../proto/fixtures/watch/cases.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let cases = cases["triggers"].as_array().unwrap();
    assert!(cases.len() > 50, "{}", cases.len());

    for item in cases {
        let index = &item["input"];
        let mut entry = index["entry"].clone();
        entry["seen"] = json!(true);
        let mut reply = index["row"].clone();
        let held = index["gate"]["draft"] == "held";
        reply["draft"] = json!(held);
        reply["branch"] = json!("b");
        if held {
            reply["headPushedAt"] = json!("2026-12-10T00:00:00.000Z");
        }
        let mut file = fake(
            serde_json::from_value(json!({
                "version": 1, "watchSince": T0,
                "workspaces": { "w": { "created": "2026-12-01T00:00:00.000Z", "repos": { "r": { "branch": "b", "pr": 7 } } } },
                "watching": { "o/r#7": entry },
            }))
            .unwrap(),
            vec![serde_json::from_value(reply).unwrap()],
        );
        file.agents = BTreeMap::from([(
            "w".to_owned(),
            AgentInfo {
                state: Some(AgentState::Done),
                at_ms: Some(FIXTURE_NOW - 60_000),
                turn_start_ms: None,
            },
        )]);
        file.config = WatchConfig::from_json(
            &json!({ "bots": index["bots"].as_array().unwrap().iter().map(|right| json!({ "regex": right["source"], "flags": right["flags"] })).collect::<Vec<_>>() }),
        );
        file.now = FIXTURE_NOW;
        let main: Vec<String> = index["gate"]["mainFailing"]
            .as_array()
            .unwrap()
            .iter()
            .map(|text| text.as_str().unwrap().to_owned())
            .collect();
        if !main.is_empty() {
            file.red.insert(
                "o/r".into(),
                MainBreak {
                    branch: "main".into(),
                    failing: main,
                },
            );
        }

        tick(&mut file);

        let want = item["triggers"].as_array().unwrap();
        assert_eq!(
            file.delivered.len(),
            usize::from(!want.is_empty()),
            "{index}"
        );
        if !want.is_empty() {
            let got =
                serde_json::to_value(&file.state.watching.as_ref().unwrap()["o/r#7"]).unwrap();
            for key in ["fired", "firedAt", "firedFor", "feedbackFired", "noticedAt"] {
                assert_eq!(got.get(key), item["fired"].get(key), "{key}: {index}");
            }
        }
    }
}

#[test]
fn a_pr_that_left_the_list_clears_its_messages() -> Res<()> {
    let mut file = fake(state(watching(json!({})))?, Vec::new());
    file.rows.as_mut().unwrap().owners = vec!["acme".to_owned()];

    tick(&mut file);

    assert_eq!(
        file.cleared,
        [
            "retarget:acme/app#7",
            "conflict:acme/app#7",
            "ci:acme/app#7"
        ]
    );
    Ok(())
}

#[test]
fn a_mergeable_green_pr_clears_its_conflict_and_ci_messages() -> Res<()> {
    let mut file = fake(state(watching(json!({})))?, vec![row(json!({}))?]);

    tick(&mut file);

    assert_eq!(file.cleared, ["conflict:acme/app#7", "ci:acme/app#7"]);
    Ok(())
}

#[test]
fn a_file_that_starts_conflicting_sends_the_conflict_task_again() -> Res<()> {
    let conflicting = row(json!({ "mergeable": "CONFLICTING" }))?;
    let mut file = fake(state(watching(json!({})))?, vec![conflicting]);
    let mut sent = |files: &[&str]| {
        file.conflicts = Some(files.iter().map(|&name| name.to_owned()).collect());
        file.now += HOUR;
        file.delivered.clear();
        tick(&mut file);
        file.delivered.len()
    };

    assert_eq!(
        [sent(&["a.rs"]), sent(&["a.rs"]), sent(&["a.rs", "b.rs"])],
        [1, 0, 1]
    );
    Ok(())
}
