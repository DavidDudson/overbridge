//! Golden replay of PR context over `tests/fixtures/pr-context.json` (the source of truth, edited by hand), and the store's behaviour with a scripted GitHub and a hand-moved clock.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::locked;
use ob_forge::{ConflictFacts, ContextReply, PrContext, StatusFacts, WatchState};
use ob_forge::{context_dir, list_stored, read_stored, status_of, write_stored};
use ob_provider_github_actions_run::CI;
use ob_provider_github_run::{
    ContextDeps, ContextProbe, Git, GitResult, Parsed, PrContextStore, RawContext, conflict_of,
    is_fresh, parse_context,
};
use pretty_assertions::assert_eq;
use regress::Regex;
use serde_json::{Value, json};

fn fixtures() -> Value {
    serde_json::from_str(include_str!("../fixtures/pr-context.json")).unwrap_or_default()
}

#[test]
fn replies_parse_as_the_typescript_ones_do() {
    for case in fixtures()["parses"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let reply: Value = serde_json::from_str(case["reply"].as_str().unwrap()).unwrap();
        let got = match parse_context(crate::bots::BOTS, &reply, "o/r", 5) {
            Ok(parsed) => json!({ "ok": serde_json::to_value(&parsed.value).unwrap() }),
            Err(err) => json!({ "error": err }),
        };
        let mut want = case["expected"].clone();
        if let Some(ok) = want.get_mut("ok").and_then(Value::as_object_mut) {
            ok.remove("v");
        }
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn statuses_match_the_typescript_ones() {
    for case in fixtures()["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let bundle: PrContext = serde_json::from_value(case["bundle"].clone()).unwrap();
        let fact_values = &case["facts"];
        let gates = fact_values["gates"]
            .as_str()
            .map(|gate| Regex::with_flags(gate, "i").unwrap());
        let spent: HashMap<String, u32> = fact_values["spent"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), u32::try_from(value.as_u64().unwrap()).unwrap()))
            .collect();
        let reruns = move |name: &str| spent.get(name).copied().unwrap_or(0);
        let watch = match fact_values["watch"].as_str().unwrap() {
            "watching" => WatchState::Watching,
            "paused" => WatchState::Paused,
            _ => WatchState::None,
        };
        let facts = StatusFacts {
            repo: fact_values["repo"].as_str().unwrap(),
            gates: gates.as_ref(),
            reruns_spent: &reruns,
            watch,
            local_head: fact_values["localHead"].as_str(),
            fresh: fact_values["fresh"].as_bool().unwrap(),
            age_ms: fact_values["ageMs"].as_u64().unwrap(),
            note: fact_values["note"].as_str(),
            bots: crate::bots::BOTS,
        };
        let got = serde_json::to_value(status_of(&bundle, &facts)).unwrap();
        assert_eq!(got, case["expected"], "{name}");
    }
}

fn pull_reply(head: &str, checks: &[(&str, &str, &str)]) -> Value {
    let ctx: Vec<Value> = checks
        .iter()
        .map(|(name, text, conclusion)| {
            json!({ "__typename": "CheckRun", "name": name, "status": text, "conclusion": conclusion,
                "detailsUrl": "https://github.com/o/r/actions/runs/9/job/11", "startedAt": "2026-03-01T09:00:00Z" })
        })
        .collect();
    json!({ "data": { "repository": { "pullRequest": {
        "title": "t", "state": "OPEN", "url": "u", "headRefOid": head, "baseRefName": "main", "baseRefOid": "b".repeat(40),
        "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN", "updatedAt": "2026-03-01T11:00:00Z",
        "reviewThreads": { "pageInfo": { "hasNextPage": false }, "nodes": [] },
        "reviews": { "pageInfo": { "hasPreviousPage": false }, "nodes": [] },
        "reviewRequests": { "pageInfo": { "hasNextPage": false }, "nodes": [] },
        "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "contexts": { "pageInfo": { "hasNextPage": false }, "nodes": ctx } } } }] } } },
        "rateLimit": { "cost": 1, "remaining": 4000, "resetAt": "2099-01-01T00:00:00Z" } } })
}

struct NoGit;

impl Git for NoGit {
    fn run(&self, _args: &[&str]) -> impl Future<Output = GitResult> + Send {
        std::future::ready(GitResult {
            ok: false,
            stdout: String::new(),
        })
    }
}

struct Fake {
    now: AtomicU64,
    reads: AtomicUsize,
    log_reads: AtomicUsize,
    log_result: Mutex<Result<String, String>>,
    reply: Mutex<Result<Value, String>>,
    probe: Mutex<Option<ContextProbe>>,
    paused: Mutex<Option<String>>,
    disk: Mutex<HashMap<(String, u64), PrContext>>,
    save_fails: Mutex<bool>,
}

#[derive(Clone)]
struct Deps(Arc<Fake>);

impl ContextDeps for Deps {
    type Clone = NoGit;

    async fn graphql(&self, slug: &str, pr: u64) -> Result<Parsed<RawContext>, String> {
        self.0.reads.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(5)).await;
        let reply = locked(&self.0.reply).clone()?;
        parse_context(crate::bots::BOTS, &reply, slug, pr)
    }

    fn probe(&self, _: &str, _: u64) -> Option<ContextProbe> {
        locked(&self.0.probe).clone()
    }

    fn logs(
        &self,
        _: &str,
        link: &str,
    ) -> Option<impl Future<Output = Result<String, String>> + Send> {
        (CI.runs.ids)(link)?;
        self.0.log_reads.fetch_add(1, Ordering::SeqCst);
        Some(std::future::ready(locked(&self.0.log_result).clone()))
    }

    fn git(&self, _: &str) -> Option<NoGit> {
        None
    }

    fn read(&self, slug: &str, pr: u64) -> Option<PrContext> {
        locked(&self.0.disk).get(&(slug.to_owned(), pr)).cloned()
    }

    fn write(&self, pr_context: &PrContext) -> Result<(), String> {
        if *self.0.save_fails.lock().map_err(|err| err.to_string())? {
            return Err("disk full".into());
        }
        self.0
            .disk
            .lock()
            .map_err(|err| err.to_string())?
            .insert((pr_context.slug.clone(), pr_context.pr), pr_context.clone());
        Ok(())
    }

    fn list(&self, slug: &str) -> Vec<u64> {
        locked(&self.0.disk)
            .keys()
            .filter(|key| key.0 == slug)
            .map(|key| key.1)
            .collect()
    }

    fn paused(&self) -> Option<String> {
        locked(&self.0.paused).clone()
    }

    fn now(&self) -> u64 {
        self.0.now.load(Ordering::SeqCst)
    }
}

fn rig(reply: Value) -> (PrContextStore<Deps>, Arc<Fake>) {
    let fake = Arc::new(Fake {
        now: AtomicU64::new(1_000_000),
        reads: AtomicUsize::new(0),
        log_reads: AtomicUsize::new(0),
        log_result: Mutex::new(Ok("tail".into())),
        reply: Mutex::new(Ok(reply)),
        probe: Mutex::new(None),
        paused: Mutex::new(None),
        disk: Mutex::new(HashMap::new()),
        save_fails: Mutex::new(false),
    });
    (PrContextStore::new(Deps(Arc::clone(&fake))), fake)
}

fn ok(context_reply: &ContextReply) -> Option<(&PrContext, u64, Option<bool>, Option<&str>)> {
    match context_reply {
        ContextReply::Ok(ok) => Some((&ok.bundle, ok.age_ms, ok.stale, ok.note.as_deref())),
        ContextReply::Failed(_) => None,
    }
}

const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[tokio::test(start_paused = true)]
async fn a_held_bundle_answers_until_it_ages_out() {
    let (store, fake) = rig(pull_reply(HEAD, &[]));
    store.get("o/r", 5, false).await;
    fake.now.fetch_add(100_000, Ordering::SeqCst);
    let hit = store.get("o/r", 5, false).await;
    assert_eq!(
        (
            ok(&hit).expect("a bundle").1,
            fake.reads.load(Ordering::SeqCst)
        ),
        (100_000, 1)
    );
    fake.now.fetch_add(21_000, Ordering::SeqCst);
    let again = store.get("o/r", 5, false).await;
    assert_eq!(
        (
            ok(&again).expect("a bundle").1,
            fake.reads.load(Ordering::SeqCst)
        ),
        (0, 2)
    );
    let stats = store.stats();
    assert_eq!(
        (
            stats.builds,
            stats.hits,
            stats.stale,
            stats.failed,
            stats.dirty
        ),
        (2, 1, 0, 0, 0)
    );
}

#[tokio::test(start_paused = true)]
async fn an_old_bundle_stays_while_the_item_store_sees_the_same_pr() {
    let (store, fake) = rig(pull_reply(HEAD, &[]));
    store.get("o/r", 5, false).await;
    fake.now.fetch_add(500_000, Ordering::SeqCst);
    let seen = |head: &str| ContextProbe {
        at: Some(1_400_000),
        head_sha: Some(head.into()),
        updated_at: Some("2026-03-01T11:00:00Z".into()),
        checks: Some("NONE".into()),
        merge_state_status: Some("CLEAN".into()),
        immutable: false,
    };
    *locked(&fake.probe) = Some(seen(HEAD));
    store.get("o/r", 5, false).await;
    assert_eq!(fake.reads.load(Ordering::SeqCst), 1);
    *locked(&fake.probe) = Some(seen(&"c".repeat(40)));
    store.get("o/r", 5, false).await;
    assert_eq!(fake.reads.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn a_write_drops_the_bundle_and_counts_what_it_touched() {
    let (store, fake) = rig(pull_reply(HEAD, &[]));
    store.get("o/r", 5, false).await;
    store.get("o/r", 6, false).await;
    assert_eq!(store.invalidate("o/r", &[]), 2);
    assert_eq!(store.invalidate("o/other", &[]), 0);
    assert_eq!(store.stats().dirty, 2);
    store.get("o/r", 5, false).await;
    assert_eq!(
        (fake.reads.load(Ordering::SeqCst), store.stats().dirty),
        (3, 1)
    );
    assert_eq!(store.invalidate("o/r", &[5, 9]), 2);
}

#[tokio::test(start_paused = true)]
async fn callers_together_share_one_read_but_a_fresh_one_goes_after_it() {
    let (store, fake) = rig(pull_reply(HEAD, &[]));
    let (first, second) = tokio::join!(store.get("o/r", 5, false), store.get("o/r", 5, false));
    assert_eq!((first, fake.reads.load(Ordering::SeqCst)), (second, 1));
    let (_, _) = tokio::join!(store.get("o/r", 5, true), store.get("o/r", 5, true));
    assert_eq!(fake.reads.load(Ordering::SeqCst), 3);
}

#[tokio::test(start_paused = true)]
async fn a_pause_or_a_failed_read_serves_the_held_bundle_as_stale() {
    let (store, fake) = rig(pull_reply(HEAD, &[]));
    *locked(&fake.paused) = Some("rate limit reached".into());
    let none = store.get("o/r", 5, false).await;
    assert_eq!(
        serde_json::to_value(&none).unwrap(),
        json!({ "ok": false, "reason": "rate limit reached", "paused": true })
    );
    *locked(&fake.paused) = None;
    store.get("o/r", 5, false).await;
    fake.now.fetch_add(200_000, Ordering::SeqCst);
    *locked(&fake.paused) = Some("rate limit reached".into());
    let held = store.get("o/r", 5, false).await;
    assert_eq!(
        (
            ok(&held).expect("a bundle").1,
            ok(&held).expect("a bundle").2,
            ok(&held).expect("a bundle").3
        ),
        (200_000, Some(true), Some("rate limit reached"))
    );
    *locked(&fake.paused) = None;
    *locked(&fake.reply) = Err("GitHub request failed: boom".into());
    let failed = store.get("o/r", 5, true).await;
    assert_eq!(
        (
            ok(&failed).expect("a bundle").2,
            ok(&failed).expect("a bundle").3
        ),
        (Some(true), Some("GitHub request failed: boom"))
    );
    let stats = store.stats();
    assert_eq!((stats.stale, stats.failed), (2, 1));
    let (store, fake) = rig(pull_reply(HEAD, &[]));
    *locked(&fake.reply) = Err("boom".into());
    assert_eq!(
        serde_json::to_value(store.get("o/r", 5, false).await).unwrap(),
        json!({ "ok": false, "reason": "boom" })
    );
}

#[tokio::test(start_paused = true)]
async fn a_failing_check_gets_its_log_once_and_keeps_it() {
    let (store, fake) = rig(pull_reply(HEAD, &[("test", "COMPLETED", "FAILURE")]));
    let first = store.get("o/r", 5, false).await;
    assert_eq!(
        ok(&first).expect("a bundle").0.failing[0]
            .log_tail
            .as_deref(),
        Some("tail")
    );
    store.get("o/r", 5, true).await;
    assert_eq!(fake.log_reads.load(Ordering::SeqCst), 1);
    assert_eq!(
        ok(&first).expect("a bundle").0.conflict.reason.as_deref(),
        Some("no clone of o/r is registered")
    );
}

#[tokio::test(start_paused = true)]
async fn at_most_six_failing_checks_get_a_log_and_the_bundle_says_it_cut_the_rest() {
    let names: Vec<String> = (0..9).map(|index| format!("check-{index}")).collect();
    let checks: Vec<(&str, &str, &str)> = names
        .iter()
        .map(|name| (name.as_str(), "COMPLETED", "FAILURE"))
        .collect();
    let mut reply = pull_reply(HEAD, &checks);
    let nodes = reply
        .pointer_mut(
            "/data/repository/pullRequest/commits/nodes/0/commit/statusCheckRollup/contexts/nodes",
        )
        .and_then(Value::as_array_mut)
        .expect("check nodes");

    for (index, node) in nodes.iter_mut().enumerate() {
        node["detailsUrl"] = json!(format!(
            "https://github.com/o/r/actions/runs/1/job/{}",
            10 + index
        ));
    }
    let (store, fake) = rig(reply);
    let built = store.get("o/r", 5, false).await;
    let bundle = ok(&built).expect("a bundle").0;

    assert_eq!(bundle.failing.len(), 6);
    assert_eq!(fake.log_reads.load(Ordering::SeqCst), 6);
    assert_eq!(bundle.truncated, vec!["failing".to_owned()]);
}

#[tokio::test(start_paused = true)]
async fn a_log_that_cannot_be_read_is_named_on_the_check_and_the_bundle_still_builds() {
    let (store, fake) = rig(pull_reply(HEAD, &[("test", "COMPLETED", "FAILURE")]));
    *locked(&fake.log_result) = Err("log expired".into());
    let built = store.get("o/r", 5, false).await;
    let check = &ok(&built).expect("a bundle").0.failing[0];

    assert_eq!(
        (check.log_tail.as_deref(), check.log_error.as_deref()),
        (None, Some("log expired"))
    );
}

#[tokio::test(start_paused = true)]
async fn a_check_with_no_actions_link_has_no_log_to_read() {
    let mut reply = pull_reply(HEAD, &[("test", "COMPLETED", "FAILURE")]);
    let nodes = reply
        .pointer_mut(
            "/data/repository/pullRequest/commits/nodes/0/commit/statusCheckRollup/contexts/nodes",
        )
        .and_then(Value::as_array_mut)
        .expect("check nodes");

    nodes[0]["detailsUrl"] = json!("https://ci.example.com/build/7");
    let (store, fake) = rig(reply);
    let built = store.get("o/r", 5, false).await;
    let check = &ok(&built).expect("a bundle").0.failing[0];

    assert_eq!(
        (
            check.log_tail.as_deref(),
            fake.log_reads.load(Ordering::SeqCst)
        ),
        (None, 0)
    );
    assert!(
        check
            .log_error
            .as_deref()
            .is_some_and(|why| why.contains("Actions"))
    );
}

#[tokio::test(start_paused = true)]
async fn a_write_that_lands_while_a_read_is_out_is_not_cleared_by_it() {
    let (store, fake) = rig(pull_reply(HEAD, &[]));
    let (_, dropped) = tokio::join!(store.get("o/r", 5, false), async {
        tokio::time::sleep(Duration::from_millis(1)).await;
        store.invalidate("o/r", &[5])
    });
    store.get("o/r", 5, false).await;

    assert_eq!((dropped, fake.reads.load(Ordering::SeqCst)), (1, 2));
}

#[tokio::test(start_paused = true)]
async fn an_unsaved_bundle_is_still_served_with_a_note() {
    let (store, fake) = rig(pull_reply(HEAD, &[]));
    *locked(&fake.save_fails) = true;
    let reply = store.get("o/r", 5, false).await;
    assert_eq!(
        ok(&reply).expect("a bundle").3,
        Some("bundle built but not saved: disk full")
    );
}

type Steps = Vec<(&'static str, bool, &'static str)>;

struct Scripted(Steps);

impl Git for Scripted {
    fn run(&self, args: &[&str]) -> impl Future<Output = GitResult> + Send {
        let scripted = self.0.iter().find(|(call, _, _)| args.contains(call));
        std::future::ready(GitResult {
            ok: scripted.is_some_and(|(_, ok, _)| *ok),
            stdout: scripted.map_or_else(String::new, |(_, _, out)| (*out).into()),
        })
    }
}

#[tokio::test]
async fn conflicts_are_measured_by_commit_id() {
    let base = "b".repeat(40);
    let cases: Vec<(Steps, &str, ConflictFacts)> = vec![
        (
            vec![("cat-file", false, "")],
            HEAD,
            unknown("commit bbbbbbbb is not in the server's clone yet"),
        ),
        (
            vec![("cat-file", true, ""), ("rev-list", true, "oops")],
            HEAD,
            unknown("git rev-list failed"),
        ),
        (
            vec![
                ("cat-file", true, ""),
                ("rev-list", true, "3\t1\n"),
                ("merge-tree", true, "tree\n"),
            ],
            HEAD,
            ConflictFacts {
                known: true,
                behind: Some(3),
                ahead: Some(1),
                conflicts: Some(false),
                files: Some(vec![]),
                reason: None,
            },
        ),
        (
            vec![
                ("cat-file", true, ""),
                ("rev-list", true, "0 2"),
                ("merge-tree", false, "tree\na.ts\n\n b.ts \n"),
            ],
            HEAD,
            ConflictFacts {
                known: true,
                behind: Some(0),
                ahead: Some(2),
                conflicts: Some(true),
                files: Some(vec!["a.ts".into(), "b.ts".into()]),
                reason: None,
            },
        ),
        (
            vec![
                ("cat-file", true, ""),
                ("rev-list", true, "0 2"),
                ("merge-tree", false, ""),
            ],
            HEAD,
            ConflictFacts {
                known: false,
                behind: Some(0),
                ahead: Some(2),
                conflicts: None,
                files: None,
                reason: Some("git merge-tree failed".into()),
            },
        ),
        (vec![], "short", unknown("GitHub gave no commit ids")),
    ];
    for (script, head, want) in cases {
        assert_eq!(
            conflict_of(&Scripted(script), &base, head).await,
            want,
            "{head}"
        );
    }
}

fn unknown(reason: &str) -> ConflictFacts {
    ConflictFacts {
        known: false,
        reason: Some(reason.into()),
        ..ConflictFacts::default()
    }
}

fn bundle(state: &str) -> Option<PrContext> {
    let reply = pull_reply(HEAD, &[]);
    let raw = serde_json::to_value(
        parse_context(crate::bots::BOTS, &reply, "o/r", 5)
            .ok()?
            .value,
    )
    .ok()?;
    let mut value = json!({ "v": 4, "builtAt": 1000, "key": "k", "failing": [], "conflict": { "known": false }, "rows": [] });
    let object = value.as_object_mut()?;
    for (key, val) in raw.as_object()? {
        if key != "rows" {
            object.insert(key.clone(), val.clone());
        }
    }
    object.insert("state".into(), json!(state));
    serde_json::from_value(value).ok()
}

#[test]
fn freshness_follows_age_probe_and_state() {
    let probe = |at, head: &str, immutable| ContextProbe {
        at: Some(at),
        head_sha: Some(head.into()),
        updated_at: Some("2026-03-01T11:00:00Z".into()),
        checks: None,
        merge_state_status: None,
        immutable,
    };
    let open = bundle("OPEN").expect("a bundle");
    let cases: Vec<(PrContext, Option<ContextProbe>, bool, u64, bool)> = vec![
        (open.clone(), None, false, 1000 + 120_000, true),
        (open.clone(), None, false, 1000 + 120_001, false),
        (open.clone(), None, true, 1000, false),
        (
            open.clone(),
            Some(probe(900, HEAD, false)),
            false,
            500_000,
            false,
        ),
        (
            open.clone(),
            Some(probe(2000, HEAD, false)),
            false,
            500_000,
            true,
        ),
        (
            open.clone(),
            Some(probe(2000, &"c".repeat(40), false)),
            false,
            500_000,
            false,
        ),
        (
            bundle("MERGED").expect("a bundle"),
            None,
            false,
            9_000_000,
            true,
        ),
        (
            bundle("MERGED").expect("a bundle"),
            Some(probe(2000, HEAD, true)),
            false,
            9_000_000,
            true,
        ),
        (
            bundle("MERGED").expect("a bundle"),
            Some(probe(2000, &"c".repeat(40), false)),
            false,
            9_000_000,
            false,
        ),
        (bundle("MERGED").expect("a bundle"), None, true, 1000, false),
        (open, None, false, 0, true),
    ];
    for (index, (byte, policy, dirty, now, want)) in cases.into_iter().enumerate() {
        assert_eq!(
            is_fresh(&byte, policy.as_ref(), dirty, now),
            want,
            "case {index}"
        );
    }
}

#[test]
fn bundles_round_trip_on_disk_and_other_files_read_as_none() {
    let dir = tempfile::tempdir().unwrap();
    let context = bundle("OPEN").expect("a bundle");
    write_stored(dir.path(), &context).unwrap();
    assert_eq!(read_stored(dir.path(), "o/r", 5), Some(context));
    assert_eq!(
        (
            read_stored(dir.path(), "o/r", 6),
            read_stored(dir.path(), "x/y", 5)
        ),
        (None, None)
    );
    std::fs::write(context_dir(dir.path()).join("o-r-7.json"), r#"{"v":1}"#).unwrap();
    std::fs::write(context_dir(dir.path()).join("o-r-x.json"), "{}").unwrap();
    assert_eq!(list_stored(dir.path(), "o/r"), vec![5]);
    assert_eq!(
        std::fs::read_to_string(context_dir(dir.path()).join("o-r-5.json"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}
