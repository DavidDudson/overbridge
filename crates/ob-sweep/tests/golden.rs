//! Parity with the TypeScript removal rules: `proto/fixtures/sweep/cases.json` is recorded from `src/merge-sweep.ts`,
//! `src/auto-remove.ts` and `src/review-env.ts` by `tools/record-sweep-fixtures.ts` (`test/sweep-fixtures.test.ts` fails when it
//! drifts), so every expected value here is one the TypeScript rules produced.
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a malformed fixture should panic with its message"
)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use ob_proto::state::{State, WorkspaceState};
use ob_sweep::{
    PortError, REMOVING_GRACE_MS, ReapCandidate, ReapPort, Reaper, ReviewEnvConfig, ReviewOpen,
    ReviewPort, ReviewRow, ReviewRows, ReviewTick, VerdictInput, every_claim_has_pr,
    is_orchestration_tab, refresh_prompt, review_plan, review_prompt, review_tick, single_claim,
    verdict_for,
};
use pretty_assertions::assert_eq;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const NOW: u64 = 1_800_000_000_000;

const KEYS: [&str; 6] = ["verdict", "claims", "reap", "plan", "tick", "prompt"];

#[test]
fn orchestration_tabs_and_the_removing_grace() {
    let tabs = &cases()["tabs"];
    for tab in strings(&tabs["orchestration"]) {
        assert!(is_orchestration_tab(&tab), "{tab}");
    }
    for tab in strings(&tabs["retired"]) {
        assert!(!is_orchestration_tab(&tab), "{tab}");
    }
    assert_eq!(json!(REMOVING_GRACE_MS), tabs["removingGraceMs"]);
}

fn cases() -> Value {
    let v: Value = serde_json::from_str(include_str!("../../../proto/fixtures/sweep/cases.json"))
        .expect("cases.json parses");
    for key in KEYS {
        assert!(
            v[key].as_array().is_some_and(|a| !a.is_empty()),
            "{key} has no cases"
        );
    }
    v
}

fn de<T: DeserializeOwned>(v: &Value) -> T {
    serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("{e}: {v}"))
}

fn list(v: &Value) -> &Vec<Value> {
    v.as_array().expect("a list")
}

fn strings(v: &Value) -> Vec<String> {
    de(v)
}

fn repo_of(slug: &str) -> Option<String> {
    (slug == "acme/app").then(|| "app".to_owned())
}

#[test]
fn verdicts() {
    for c in list(&cases()["verdict"]) {
        let i = &c["input"];
        let workspace: WorkspaceState = de(&i["workspace"]);
        let input = VerdictInput {
            ws: i["ws"].as_str().expect("ws"),
            workspace: &workspace,
            merged: i["merged"].as_bool().expect("merged"),
            now: i["now"].as_u64().expect("now"),
            open_proposals: i["openProposals"].as_u64().expect("openProposals"),
        };
        let clean = i["clean"].as_bool().expect("clean");
        let got = verdict_for(&input, |_| false, || Ok(clean)).expect("a verdict");
        assert_eq!(json!(got), c["verdict"], "{}", c["name"]);
    }
}

#[test]
fn claims() {
    for c in list(&cases()["claims"]) {
        let w: WorkspaceState = de(&json!({ "created": "now", "repos": c["repos"] }));
        assert_eq!(json!(every_claim_has_pr(&w)), c["every"], "{}", c["name"]);
        assert_eq!(json!(single_claim(&w)), c["single"], "{}", c["name"]);
    }
}

/// The reaper's world as one script sets it, changed between steps.
struct World {
    ended: BTreeSet<String>,
    dirty: RefCell<BTreeSet<String>>,
    proposals: BTreeMap<String, u64>,
    throws: RefCell<BTreeMap<String, String>>,
    removed: RefCell<Vec<String>>,
    git_checks: RefCell<Vec<String>>,
}

impl World {
    fn boom(&self, ws: &str, what: &str) -> Result<(), PortError> {
        match self.throws.borrow().get(ws) {
            Some(w) if w == what => Err(PortError::new(format!("{what} failed for {ws}"))),
            _ => Ok(()),
        }
    }
}

impl ReapPort for World {
    fn ended_for_good(&self, ws: &str) -> Result<bool, PortError> {
        self.boom(ws, "ended")?;
        Ok(self.ended.contains(ws))
    }
    fn git_clean(&self, ws: &str) -> Result<bool, PortError> {
        self.git_checks.borrow_mut().push(ws.to_owned());
        self.boom(ws, "git")?;
        Ok(!self.dirty.borrow().contains(ws))
    }
    fn remove(&self, ws: &str) -> Result<Option<String>, PortError> {
        self.boom(ws, "remove")?;
        self.removed.borrow_mut().push(ws.to_owned());
        Ok(None)
    }
    fn open_proposals(&self, ws: &str) -> Result<u64, PortError> {
        Ok(self.proposals.get(ws).copied().unwrap_or(0))
    }
}

fn candidate(v: &Value) -> ReapCandidate {
    ReapCandidate {
        tab: v["tab"].as_str().expect("tab").to_owned(),
        error: v["error"].as_str().map(str::to_owned),
        fault: v["fault"].as_str().map(str::to_owned),
        admin: v["admin"].as_bool().unwrap_or(false),
        parked: false,
    }
}

#[test]
fn the_reaper() {
    for c in list(&cases()["reap"]) {
        let s = &c["script"];
        let world = World {
            ended: strings(&s["ended"]).into_iter().collect(),
            dirty: RefCell::new(strings(&s["dirty"]).into_iter().collect()),
            proposals: de(&s["proposals"]),
            throws: RefCell::new(de(&s["throws"])),
            removed: RefCell::default(),
            git_checks: RefCell::default(),
        };
        let mut reaper = Reaper::new();
        for (step, want) in list(&s["steps"]).iter().zip(list(&c["steps"])) {
            if let Some(dirty) = step.get("dirty") {
                *world.dirty.borrow_mut() = strings(dirty).into_iter().collect();
            }
            if let Some(throws) = step.get("throws") {
                *world.throws.borrow_mut() = de(throws);
            }
            world.removed.borrow_mut().clear();
            world.git_checks.borrow_mut().clear();
            let candidates: Vec<ReapCandidate> =
                list(&step["candidates"]).iter().map(candidate).collect();
            let got = reaper.reap(&candidates, step["nowMs"].as_u64().expect("nowMs"), &world);
            let name = &c["name"];
            assert_eq!(
                json!(world.removed.borrow().clone()),
                want["removed"],
                "{name}"
            );
            assert_eq!(
                json!(world.git_checks.borrow().clone()),
                want["gitChecks"],
                "{name}"
            );
            assert_eq!(json!(got.unsaved), want["unsaved"], "{name}");
            assert_eq!(json!(got.faults), want["faults"], "{name}");
        }
    }
}

fn open_view(opens: &[ReviewOpen]) -> Value {
    json!(
        opens
            .iter()
            .map(|o| json!({ "ws": o.ws, "repo": o.repo, "number": o.row.number }))
            .collect::<Vec<_>>()
    )
}

#[test]
fn review_plans() {
    for c in list(&cases()["plan"]) {
        let i = &c["input"];
        let read = ReviewRows {
            rows: de(&i["rows"]),
            complete: i["complete"].as_bool().expect("complete"),
        };
        let state: State = de(&i["state"]);
        let config: ReviewEnvConfig = de(&i["config"]);
        let got = review_plan(&read, &state, &config, repo_of, NOW, &|_| true);
        let want = &c["plan"];
        let want_open: Vec<Value> = list(&want["open"])
            .iter()
            .map(|o| json!({ "ws": o["ws"], "repo": o["repo"], "number": o["row"]["number"] }))
            .collect();
        assert_eq!(open_view(&got.open), json!(want_open), "{}", c["name"]);
        assert_eq!(json!(got.refresh), want["refresh"], "{}", c["name"]);
        assert_eq!(json!(got.finish), want["finish"], "{}", c["name"]);
    }
}

struct Env {
    rows: Vec<ReviewRow>,
    focused: Option<String>,
    refuse: Option<String>,
    fail_open: Vec<u64>,
    calls: RefCell<Vec<String>>,
}

impl ReviewPort for Env {
    fn open(&self, o: &ReviewOpen, prompt: &str) -> Result<(), PortError> {
        if self.fail_open.contains(&o.row.number) {
            return Err(PortError::new("boom"));
        }
        let same = prompt == review_prompt(&o.row.url);
        self.calls
            .borrow_mut()
            .push(format!("open {} {same}", o.ws));
        Ok(())
    }
    fn tell(&self, ws: &str, prompt: &str) -> Result<(), PortError> {
        let head = self
            .rows
            .iter()
            .find(|r| format!("review-app-{}", r.number) == ws)
            .and_then(|r| r.head.clone())
            .unwrap_or_default();
        let pr = ws
            .rsplit('-')
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        let same = prompt == refresh_prompt(&head, pr);
        self.calls.borrow_mut().push(format!("tell {ws} {same}"));
        Ok(())
    }
    fn mark_preparing(&self, ws: &str, head: &str) -> Result<(), PortError> {
        self.calls
            .borrow_mut()
            .push(format!("preparing {ws} {head}"));
        Ok(())
    }
    fn remove(&self, ws: &str) -> Result<Option<String>, PortError> {
        self.calls.borrow_mut().push(format!("remove {ws}"));
        Ok(self
            .refuse
            .as_ref()
            .filter(|r| ws.ends_with(r.as_str()))
            .map(|_| "has unpushed work".to_owned()))
    }
    fn focused(&self) -> Option<String> {
        self.focused.clone()
    }
}

#[test]
fn review_ticks() {
    for c in list(&cases()["tick"]) {
        let i = &c["input"];
        let state: State = de(&i["state"]);
        let config: ReviewEnvConfig = de(&i["config"]);
        let read: Option<ReviewRows> = (!i["rows"].is_null()).then(|| ReviewRows {
            rows: de(&i["rows"]["rows"]),
            complete: i["rows"]["complete"].as_bool().expect("complete"),
        });
        let env = Env {
            rows: read.as_ref().map_or_else(Vec::new, |r| r.rows.clone()),
            focused: i["focused"].as_str().map(str::to_owned),
            refuse: i["refuse"].as_str().map(str::to_owned),
            fail_open: de(&i["failOpen"]),
            calls: RefCell::default(),
        };
        let tick = ReviewTick {
            config: &config,
            state: &state,
            rows: read.as_ref(),
            now: NOW,
        };
        let got = review_tick(&tick, repo_of, &|_| true, &env);
        let want = &c["report"];
        let name = &c["name"];
        assert_eq!(json!(got.opened), want["opened"], "{name}");
        assert_eq!(json!(got.refreshed), want["refreshed"], "{name}");
        assert_eq!(json!(got.removed), want["removed"], "{name}");
        assert_eq!(json!(got.failed), want["failed"], "{name}");
        assert_eq!(json!(got.log), c["log"], "{name}");
        assert_eq!(json!(env.calls.borrow().clone()), c["calls"], "{name}");
    }
}

#[test]
fn prompts() {
    for c in list(&cases()["prompt"]) {
        let i = &c["input"];
        let got = match c["kind"].as_str().expect("kind") {
            "review" => review_prompt(i["url"].as_str().expect("url")),
            "refresh" => refresh_prompt(
                i["head"].as_str().expect("head"),
                i["pr"].as_u64().expect("pr"),
            ),
            other => panic!("unknown prompt kind {other}"),
        };
        assert_eq!(json!(got), c["prompt"], "{i}");
    }
}
