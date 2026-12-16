//! Golden cases in `proto/fixtures/sweep/cases.json` (the source of truth, edited by hand when the rule changes).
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
    let doc: Value = serde_json::from_str(include_str!("../../../proto/fixtures/sweep/cases.json"))
        .expect("cases.json parses");
    for key in KEYS {
        assert!(
            doc[key].as_array().is_some_and(|list| !list.is_empty()),
            "{key} has no cases"
        );
    }
    doc
}

fn de<Out: DeserializeOwned>(doc: &Value) -> Out {
    serde_json::from_value(doc.clone()).unwrap_or_else(|err| panic!("{err}: {doc}"))
}

fn list(doc: &Value) -> &Vec<Value> {
    doc.as_array().expect("a list")
}

fn strings(doc: &Value) -> Vec<String> {
    de(doc)
}

fn repo_of(slug: &str) -> Option<String> {
    (slug == "acme/app").then(|| "app".to_owned())
}

#[test]
fn verdicts() {
    for case in list(&cases()["verdict"]) {
        let raw = &case["input"];
        let workspace: WorkspaceState = de(&raw["workspace"]);
        let input = VerdictInput {
            ws: raw["ws"].as_str().expect("ws"),
            workspace: &workspace,
            merged: raw["merged"].as_bool().expect("merged"),
            now: raw["now"].as_u64().expect("now"),
            open_proposals: raw["openProposals"].as_u64().expect("openProposals"),
        };
        let clean = raw["clean"].as_bool().expect("clean");
        let got = verdict_for(&input, |_| false, || Ok(clean)).expect("a verdict");
        assert_eq!(json!(got), case["verdict"], "{}", case["name"]);
    }
}

#[test]
fn claims() {
    for case in list(&cases()["claims"]) {
        let workspace: WorkspaceState = de(&json!({ "created": "now", "repos": case["repos"] }));
        assert_eq!(
            json!(every_claim_has_pr(&workspace)),
            case["every"],
            "{}",
            case["name"]
        );
        assert_eq!(
            json!(single_claim(&workspace)),
            case["single"],
            "{}",
            case["name"]
        );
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
            Some(workspace) if workspace == what => {
                Err(PortError::new(format!("{what} failed for {ws}")))
            }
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

fn candidate(doc: &Value) -> ReapCandidate {
    ReapCandidate {
        tab: doc["tab"].as_str().expect("tab").to_owned(),
        error: doc["error"].as_str().map(str::to_owned),
        fault: doc["fault"].as_str().map(str::to_owned),
        admin: doc["admin"].as_bool().unwrap_or(false),
        parked: false,
    }
}

#[test]
fn the_reaper() {
    for case in list(&cases()["reap"]) {
        let script = &case["script"];
        let world = World {
            ended: strings(&script["ended"]).into_iter().collect(),
            dirty: RefCell::new(strings(&script["dirty"]).into_iter().collect()),
            proposals: de(&script["proposals"]),
            throws: RefCell::new(de(&script["throws"])),
            removed: RefCell::default(),
            git_checks: RefCell::default(),
        };
        let mut reaper = Reaper::new();
        for (step, want) in list(&script["steps"]).iter().zip(list(&case["steps"])) {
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
            let name = &case["name"];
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
            .map(|open| json!({ "ws": open.ws, "repo": open.repo, "number": open.row.number }))
            .collect::<Vec<_>>()
    )
}

#[test]
fn review_plans() {
    for case in list(&cases()["plan"]) {
        let input = &case["input"];
        let read = ReviewRows {
            rows: de(&input["rows"]),
            complete: input["complete"].as_bool().expect("complete"),
        };
        let state: State = de(&input["state"]);
        let config: ReviewEnvConfig = de(&input["config"]);
        let tick = ReviewTick {
            config: &config,
            state: &state,
            rows: None,
            now: NOW,
        };
        let got = review_plan(&read, &tick, repo_of, &|_| true);
        let want = &case["plan"];
        let want_open: Vec<Value> = list(&want["open"])
            .iter()
            .map(|open| json!({ "ws": open["ws"], "repo": open["repo"], "number": open["row"]["number"] }))
            .collect();
        assert_eq!(open_view(&got.open), json!(want_open), "{}", case["name"]);
        assert_eq!(json!(got.refresh), want["refresh"], "{}", case["name"]);
        assert_eq!(json!(got.finish), want["finish"], "{}", case["name"]);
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
    fn open(&self, open: &ReviewOpen, prompt: &str) -> Result<(), PortError> {
        if self.fail_open.contains(&open.row.number) {
            return Err(PortError::new("boom"));
        }
        let same = prompt == review_prompt(&open.row.url);
        self.calls
            .borrow_mut()
            .push(format!("open {} {same}", open.ws));
        Ok(())
    }
    fn tell(&self, ws: &str, prompt: &str) -> Result<(), PortError> {
        let head = self
            .rows
            .iter()
            .find(|review| format!("review-app-{}", review.number) == ws)
            .and_then(|review| review.head.clone())
            .unwrap_or_default();
        let pr = ws
            .rsplit('-')
            .next()
            .and_then(|num| num.parse().ok())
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
            .filter(|review| ws.ends_with(review.as_str()))
            .map(|_| "has unpushed work".to_owned()))
    }
    fn focused(&self) -> Option<String> {
        self.focused.clone()
    }
}

#[test]
fn review_ticks() {
    for case in list(&cases()["tick"]) {
        let input = &case["input"];
        let state: State = de(&input["state"]);
        let config: ReviewEnvConfig = de(&input["config"]);
        let read: Option<ReviewRows> = (!input["rows"].is_null()).then(|| ReviewRows {
            rows: de(&input["rows"]["rows"]),
            complete: input["rows"]["complete"].as_bool().expect("complete"),
        });
        let env = Env {
            rows: read
                .as_ref()
                .map_or_else(Vec::new, |review| review.rows.clone()),
            focused: input["focused"].as_str().map(str::to_owned),
            refuse: input["refuse"].as_str().map(str::to_owned),
            fail_open: de(&input["failOpen"]),
            calls: RefCell::default(),
        };
        let tick = ReviewTick {
            config: &config,
            state: &state,
            rows: read.as_ref(),
            now: NOW,
        };
        let got = review_tick(&tick, repo_of, &|_| true, &env);
        let want = &case["report"];
        let name = &case["name"];
        assert_eq!(json!(got.opened), want["opened"], "{name}");
        assert_eq!(json!(got.refreshed), want["refreshed"], "{name}");
        assert_eq!(json!(got.removed), want["removed"], "{name}");
        assert_eq!(json!(got.failed), want["failed"], "{name}");
        assert_eq!(json!(got.log), case["log"], "{name}");
        assert_eq!(json!(env.calls.borrow().clone()), case["calls"], "{name}");
    }
}

#[test]
fn prompts() {
    for case in list(&cases()["prompt"]) {
        let input = &case["input"];
        let got = match case["kind"].as_str().expect("kind") {
            "review" => review_prompt(input["url"].as_str().expect("url")),
            "refresh" => refresh_prompt(
                input["head"].as_str().expect("head"),
                input["pr"].as_u64().expect("pr"),
            ),
            other => panic!("unknown prompt kind {other}"),
        };
        assert_eq!(json!(got), case["prompt"], "{input}");
    }
}
