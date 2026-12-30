//! Cases are in `proto/fixtures/sweep/cases.json`, the source of truth; edit them by hand when the rule changes.
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;

use ob_proto::state::{CleanupRecord, State, Workspace, WorkspaceBlocker};
use ob_sweep::{
    AgentFacts, AgentSource, BlockerFacts, BlockerVerdict, PortError, REMOVING_GRACE_MS,
    ReapCandidate, ReapPort, Reaper, Refresh, Removal, ReviewEnvConfig, ReviewOpen, ReviewPort,
    ReviewRow, ReviewRows, ReviewTick, SweepFacts, VerdictInput, blocker_verdict,
    every_claim_has_pr, is_orchestration_tab, merged_check_waits, merged_prompt, record_marks,
    refresh_prompt, review_plan, review_prompt, review_tick, single_claim, verdict_for,
};
use pretty_assertions::assert_eq;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

type Res<T> = Result<T, Box<dyn Error>>;

const NOW: u64 = 1_800_000_000_000;

const KEYS: [&str; 10] = [
    "checkWait",
    "marks",
    "verdict",
    "claims",
    "reap",
    "plan",
    "tick",
    "prompt",
    "block",
    "blockPrompt",
];

#[test]
fn orchestration_tabs_and_the_removing_grace() -> Res<()> {
    let tabs = &cases()?["tabs"];
    for tab in strings(&tabs["orchestration"])? {
        assert!(is_orchestration_tab(&tab), "{tab}");
    }
    for tab in strings(&tabs["retired"])? {
        assert!(!is_orchestration_tab(&tab), "{tab}");
    }
    assert_eq!(
        json!(REMOVING_GRACE_MS),
        tabs["removingGraceMs"],
        "the removing grace"
    );
    Ok(())
}

fn cases() -> Res<Value> {
    let doc: Value =
        serde_json::from_str(include_str!("../../../proto/fixtures/sweep/cases.json"))?;
    for key in KEYS {
        assert!(
            doc.get(key)
                .and_then(Value::as_array)
                .is_some_and(|list| !list.is_empty()),
            "{key} has no cases"
        );
    }
    Ok(doc)
}

fn de<Out: DeserializeOwned>(doc: &Value) -> Res<Out> {
    serde_json::from_value(doc.clone()).map_err(|err| format!("{err}: {doc}").into())
}

fn list(doc: &Value) -> Res<&Vec<Value>> {
    doc.as_array()
        .ok_or_else(|| format!("not a list: {doc}").into())
}

fn strings(doc: &Value) -> Res<Vec<String>> {
    de(doc)
}

fn str_of<'doc>(doc: &'doc Value, what: &str) -> Res<&'doc str> {
    doc.as_str()
        .ok_or_else(|| format!("{what} is not a string: {doc}").into())
}

fn u64_of(doc: &Value, what: &str) -> Res<u64> {
    doc.as_u64()
        .ok_or_else(|| format!("{what} is not a number: {doc}").into())
}

fn bool_of(doc: &Value, what: &str) -> Res<bool> {
    doc.as_bool()
        .ok_or_else(|| format!("{what} is not a bool: {doc}").into())
}

fn repo_of(slug: &str) -> Option<String> {
    (slug == "acme/app").then(|| "app".to_owned())
}

#[test]
fn marks() -> Res<()> {
    for case in list(&cases()?["marks"])? {
        let mut state: State = de(&case["state"])?;
        let removals: Vec<Removal> = case["removals"]
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|row| {
                Ok(Removal {
                    ws: str_of(&row["ws"], "ws")?.to_owned(),
                    cause: de(&row["cause"])?,
                })
            })
            .collect::<Res<_>>()?;
        let heads: BTreeMap<String, BTreeMap<String, String>> = de(&case["heads"])?;
        let faulted: BTreeSet<String> = de(&case["faulted"])?;
        let at = str_of(&case["at"], "at")?;
        let changed = record_marks(&mut state, &removals, &heads, &faulted, at);
        let got: BTreeMap<String, Value> = state
            .workspaces
            .iter()
            .map(|(ws, work)| (ws.clone(), json!(work.marked_for_removal)))
            .collect();

        assert_eq!(json!(got), case["want"], "{}", case["name"]);
        assert_eq!(json!(changed), case["changed"], "{} changed", case["name"]);
    }
    Ok(())
}

#[test]
fn verdicts() -> Res<()> {
    for case in list(&cases()?["verdict"])? {
        let raw = &case["input"];
        let workspace: Workspace = de(&raw["workspace"])?;
        let input = VerdictInput {
            ws: str_of(&raw["ws"], "ws")?,
            workspace: &workspace,
            merged: bool_of(&raw["merged"], "merged")?,
            now: u64_of(&raw["now"], "now")?,
            agent: match raw.get("agent") {
                Some(agent) => de(agent)?,
                None => AgentFacts::default(),
            },
        };
        let clean = bool_of(&raw["clean"], "clean")?;
        let got = verdict_for(&input, |_| false, || Ok(clean))?;
        assert_eq!(json!(got), case["verdict"], "{}", case["name"]);
    }
    Ok(())
}

struct Facts {
    merged: bool,
    clean: bool,
}

impl AgentSource for Facts {
    fn agent(&self, _: &str) -> Result<AgentFacts, PortError> {
        Ok(AgentFacts::default())
    }
}

impl SweepFacts for Facts {
    fn cache_at(&self, _: &str) -> Result<Option<u64>, PortError> {
        Ok(Some(NOW))
    }

    fn merged(&self, _: &str) -> Result<bool, PortError> {
        Ok(self.merged)
    }

    fn clean(&self, _: &str) -> Result<bool, PortError> {
        Ok(self.clean)
    }

    fn rm_ok(&self, _: &str) -> Result<bool, PortError> {
        Ok(false)
    }
}

struct Fresh;

impl Refresh for Fresh {
    fn refresh(&mut self, _: &str) {}
}

#[test]
fn check_waits() -> Res<()> {
    for case in list(&cases()?["checkWait"])? {
        let state: State = de(&case["state"])?;
        let facts = Facts {
            merged: bool_of(&case["merged"], "merged")?,
            clean: bool_of(&case["clean"], "clean")?,
        };
        let got = merged_check_waits(&state, NOW, &|_| true, &facts, &mut Fresh);

        assert_eq!(json!(got), case["want"], "{}", case["name"]);
    }
    Ok(())
}

#[test]
fn claims() -> Res<()> {
    for case in list(&cases()?["claims"])? {
        let workspace: Workspace = de(&json!({ "created": "now", "repos": case["repos"] }))?;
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
    Ok(())
}

/// One script's world, changed between steps.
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

fn candidate(doc: &Value) -> Res<ReapCandidate> {
    Ok(ReapCandidate {
        tab: str_of(&doc["tab"], "tab")?.to_owned(),
        error: doc["error"].as_str().map(str::to_owned),
        fault: doc["fault"].as_str().map(str::to_owned),
        admin: doc["admin"].as_bool().unwrap_or(false),
        parked: false,
    })
}

#[test]
fn the_reaper() -> Res<()> {
    for case in list(&cases()?["reap"])? {
        let script = &case["script"];
        let world = World {
            ended: strings(&script["ended"])?.into_iter().collect(),
            dirty: RefCell::new(strings(&script["dirty"])?.into_iter().collect()),
            proposals: de(&script["proposals"])?,
            throws: RefCell::new(de(&script["throws"])?),
            removed: RefCell::default(),
            git_checks: RefCell::default(),
        };
        let mut reaper = Reaper::new();
        for (step, want) in list(&script["steps"])?.iter().zip(list(&case["steps"])?) {
            if let Some(dirty) = step.get("dirty") {
                *world.dirty.borrow_mut() = strings(dirty)?.into_iter().collect();
            }
            if let Some(throws) = step.get("throws") {
                *world.throws.borrow_mut() = de(throws)?;
            }
            world.removed.borrow_mut().clear();
            world.git_checks.borrow_mut().clear();
            let candidates = list(&step["candidates"])?
                .iter()
                .map(candidate)
                .collect::<Res<Vec<ReapCandidate>>>()?;
            let got = reaper.reap(&candidates, u64_of(&step["nowMs"], "nowMs")?, &world);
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
    Ok(())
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
fn review_plans() -> Res<()> {
    for case in list(&cases()?["plan"])? {
        let input = &case["input"];
        let read = ReviewRows {
            rows: de(&input["rows"])?,
            complete: bool_of(&input["complete"], "complete")?,
        };
        let state: State = de(&input["state"])?;
        let config: ReviewEnvConfig = de(&input["config"])?;
        let silenced: Option<BTreeSet<String>> = de(&input["silenced"])?;
        let tick = ReviewTick {
            config: &config,
            state: &state,
            rows: None,
            silenced: &silenced.unwrap_or_default(),
            now: NOW,
        };
        let got = review_plan(&read, &tick, repo_of, &|_| true);
        let want = &case["plan"];
        let want_open: Vec<Value> = list(&want["open"])?
            .iter()
            .map(|open| json!({ "ws": open["ws"], "repo": open["repo"], "number": open["row"]["number"] }))
            .collect();
        assert_eq!(open_view(&got.open), json!(want_open), "{}", case["name"]);
        assert_eq!(json!(got.refresh), want["refresh"], "{}", case["name"]);
        assert_eq!(json!(got.finish), want["finish"], "{}", case["name"]);
        for (key, got) in [("silenced", got.silenced), ("forget", got.forget)] {
            let want = want.get(key).cloned().unwrap_or_else(|| json!([]));

            assert_eq!(json!(got), want, "{}", case["name"]);
        }
    }
    Ok(())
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
    fn forget(&self, keys: &[String]) -> Result<(), PortError> {
        self.calls
            .borrow_mut()
            .push(format!("forget {}", keys.join(" ")));
        Ok(())
    }
    fn focused(&self) -> Option<String> {
        self.focused.clone()
    }
}

#[test]
fn review_ticks() -> Res<()> {
    for case in list(&cases()?["tick"])? {
        let input = &case["input"];
        let state: State = de(&input["state"])?;
        let config: ReviewEnvConfig = de(&input["config"])?;
        let read: Option<ReviewRows> = if input["rows"].is_null() {
            None
        } else {
            Some(ReviewRows {
                rows: de(&input["rows"]["rows"])?,
                complete: bool_of(&input["rows"]["complete"], "complete")?,
            })
        };
        let env = Env {
            rows: read
                .as_ref()
                .map_or_else(Vec::new, |review| review.rows.clone()),
            focused: input["focused"].as_str().map(str::to_owned),
            refuse: input["refuse"].as_str().map(str::to_owned),
            fail_open: de(&input["failOpen"])?,
            calls: RefCell::default(),
        };
        let tick = ReviewTick {
            config: &config,
            state: &state,
            rows: read.as_ref(),
            silenced: &BTreeSet::new(),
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
    Ok(())
}

#[test]
fn blockers() -> Res<()> {
    for case in list(&cases()?["block"])? {
        let facts = &case["facts"];
        let cleanups: Vec<CleanupRecord> = de(&facts["cleanups"])?;
        let got = blocker_verdict(
            str_of(&case["workspace"], "workspace")?,
            &BlockerFacts {
                present: facts["present"].as_bool().unwrap_or_default(),
                merged: facts["merged"].as_bool().unwrap_or_default(),
                cleanups: &cleanups,
                since: str_of(&facts["since"], "since")?,
            },
        );
        let verdict = match got.verdict {
            BlockerVerdict::Wait => "wait",
            BlockerVerdict::Merged => "merged",
            BlockerVerdict::Gone => "gone",
        };
        let name = &case["name"];
        assert_eq!(json!(verdict), case["want"]["verdict"], "{name}");
        assert_eq!(json!(got.why), case["want"]["why"], "{name}");
    }
    Ok(())
}

#[test]
fn block_prompts() -> Res<()> {
    for case in list(&cases()?["blockPrompt"])? {
        let blocker: WorkspaceBlocker = de(&case["blocker"])?;
        assert_eq!(
            json!(merged_prompt(&blocker)),
            case["want"],
            "{}",
            case["blocker"]
        );
    }
    Ok(())
}

#[test]
fn prompts() -> Res<()> {
    for case in list(&cases()?["prompt"])? {
        let input = &case["input"];
        let got = match str_of(&case["kind"], "kind")? {
            "review" => review_prompt(str_of(&input["url"], "url")?),
            "refresh" => {
                refresh_prompt(str_of(&input["head"], "head")?, u64_of(&input["pr"], "pr")?)
            }
            other => return Err(format!("unknown prompt kind {other}").into()),
        };
        assert_eq!(json!(got), case["prompt"], "{input}");
    }
    Ok(())
}
