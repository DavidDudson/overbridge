//! Golden replay of PR context over `tests/fixtures/pr-context.json` (the source of truth, edited by hand), and the store's behaviour with a scripted GitHub and a hand-moved clock.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unused_async_trait_impl,
    clippy::type_complexity,
    reason = "test code: a panic is the failure"
)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ob_gh::{
    ConflictFacts, ContextDeps, ContextProbe, ContextReply, Git, GitResult, LogTarget, Parsed,
    PrContext, PrContextStore, RawContext, StatusFacts, WatchState, conflict_of, context_dir,
    is_fresh, list_stored, parse_context, read_stored, status_of, write_stored,
};
use pretty_assertions::assert_eq;
use regex::Regex;
use serde_json::{Value, json};

fn fixtures() -> Value {
    serde_json::from_str(include_str!("fixtures/pr-context.json")).unwrap()
}

#[test]
fn replies_parse_as_the_typescript_ones_do() {
    for case in fixtures()["parses"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let reply: Value = serde_json::from_str(case["reply"].as_str().unwrap()).unwrap();
        let got = match parse_context(&reply, "o/r", 5) {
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
            .map(|gate| Regex::new(&format!("(?i){gate}")).unwrap());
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
    async fn run(&self, _args: &[&str]) -> GitResult {
        GitResult {
            ok: false,
            stdout: String::new(),
        }
    }
}

struct Fake {
    now: AtomicU64,
    reads: AtomicUsize,
    log_reads: AtomicUsize,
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
        let reply = self.0.reply.lock().unwrap().clone()?;
        parse_context(&reply, slug, pr)
    }

    fn probe(&self, _: &str, _: u64) -> Option<ContextProbe> {
        self.0.probe.lock().unwrap().clone()
    }

    async fn logs(&self, _: &str, _: &LogTarget) -> Result<String, String> {
        self.0.log_reads.fetch_add(1, Ordering::SeqCst);
        Ok("tail".into())
    }

    fn git(&self, _: &str) -> Option<NoGit> {
        None
    }

    fn read(&self, slug: &str, pr: u64) -> Option<PrContext> {
        self.0
            .disk
            .lock()
            .unwrap()
            .get(&(slug.to_owned(), pr))
            .cloned()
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
        self.0
            .disk
            .lock()
            .unwrap()
            .keys()
            .filter(|key| key.0 == slug)
            .map(|key| key.1)
            .collect()
    }

    fn paused(&self) -> Option<String> {
        self.0.paused.lock().unwrap().clone()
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
        reply: Mutex::new(Ok(reply)),
        probe: Mutex::new(None),
        paused: Mutex::new(None),
        disk: Mutex::new(HashMap::new()),
        save_fails: Mutex::new(false),
    });
    (PrContextStore::new(Deps(Arc::clone(&fake))), fake)
}

fn ok(context_reply: &ContextReply) -> (&PrContext, u64, Option<bool>, Option<&str>) {
    match context_reply {
        ContextReply::Ok(ok) => (&ok.bundle, ok.age_ms, ok.stale, ok.note.as_deref()),
        ContextReply::Failed(failed) => panic!("no bundle: {}", failed.reason),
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
        (ok(&hit).1, fake.reads.load(Ordering::SeqCst)),
        (100_000, 1)
    );
    fake.now.fetch_add(21_000, Ordering::SeqCst);
    let again = store.get("o/r", 5, false).await;
    assert_eq!((ok(&again).1, fake.reads.load(Ordering::SeqCst)), (0, 2));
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
    *fake.probe.lock().unwrap() = Some(seen(HEAD));
    store.get("o/r", 5, false).await;
    assert_eq!(fake.reads.load(Ordering::SeqCst), 1);
    *fake.probe.lock().unwrap() = Some(seen(&"c".repeat(40)));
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
    *fake.paused.lock().unwrap() = Some("rate limit reached".into());
    let none = store.get("o/r", 5, false).await;
    assert_eq!(
        serde_json::to_value(&none).unwrap(),
        json!({ "ok": false, "reason": "rate limit reached", "paused": true })
    );
    *fake.paused.lock().unwrap() = None;
    store.get("o/r", 5, false).await;
    fake.now.fetch_add(200_000, Ordering::SeqCst);
    *fake.paused.lock().unwrap() = Some("rate limit reached".into());
    let held = store.get("o/r", 5, false).await;
    assert_eq!(
        (ok(&held).1, ok(&held).2, ok(&held).3),
        (200_000, Some(true), Some("rate limit reached"))
    );
    *fake.paused.lock().unwrap() = None;
    *fake.reply.lock().unwrap() = Err("GitHub request failed: boom".into());
    let failed = store.get("o/r", 5, true).await;
    assert_eq!(
        (ok(&failed).2, ok(&failed).3),
        (Some(true), Some("GitHub request failed: boom"))
    );
    let stats = store.stats();
    assert_eq!((stats.stale, stats.failed), (2, 1));
    let (store, fake) = rig(pull_reply(HEAD, &[]));
    *fake.reply.lock().unwrap() = Err("boom".into());
    assert_eq!(
        serde_json::to_value(store.get("o/r", 5, false).await).unwrap(),
        json!({ "ok": false, "reason": "boom" })
    );
}

#[tokio::test(start_paused = true)]
async fn a_failing_check_gets_its_log_once_and_keeps_it() {
    let (store, fake) = rig(pull_reply(HEAD, &[("test", "COMPLETED", "FAILURE")]));
    let first = store.get("o/r", 5, false).await;
    assert_eq!(ok(&first).0.failing[0].log_tail.as_deref(), Some("tail"));
    store.get("o/r", 5, true).await;
    assert_eq!(fake.log_reads.load(Ordering::SeqCst), 1);
    assert_eq!(
        ok(&first).0.conflict.reason.as_deref(),
        Some("no clone of o/r is registered")
    );
}

#[tokio::test(start_paused = true)]
async fn an_unsaved_bundle_is_still_served_with_a_note() {
    let (store, fake) = rig(pull_reply(HEAD, &[]));
    *fake.save_fails.lock().unwrap() = true;
    let reply = store.get("o/r", 5, false).await;
    assert_eq!(ok(&reply).3, Some("bundle built but not saved: disk full"));
}

struct Scripted(Vec<(&'static str, bool, &'static str)>);

impl Git for Scripted {
    async fn run(&self, args: &[&str]) -> GitResult {
        let (_, ok, out) = self
            .0
            .iter()
            .find(|(call, _, _)| args.contains(call))
            .unwrap();
        GitResult {
            ok: *ok,
            stdout: (*out).into(),
        }
    }
}

#[tokio::test]
async fn conflicts_are_measured_by_commit_id() {
    let base = "b".repeat(40);
    let cases: Vec<(Vec<(&str, bool, &str)>, &str, ConflictFacts)> = vec![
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

fn bundle(state: &str) -> PrContext {
    let reply = pull_reply(HEAD, &[]);
    let raw = parse_context(&reply, "o/r", 5).unwrap().value;
    let mut value = json!({ "v": 2, "builtAt": 1000, "key": "k", "failing": [], "conflict": { "known": false }, "rows": [] });
    let object = value.as_object_mut().unwrap();
    for (key, val) in serde_json::to_value(&raw).unwrap().as_object().unwrap() {
        if key != "rows" {
            object.insert(key.clone(), val.clone());
        }
    }
    object.insert("state".into(), json!(state));
    serde_json::from_value(value).unwrap()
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
    let open = bundle("OPEN");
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
        (bundle("MERGED"), None, false, 9_000_000, true),
        (
            bundle("MERGED"),
            Some(probe(2000, HEAD, true)),
            false,
            9_000_000,
            true,
        ),
        (
            bundle("MERGED"),
            Some(probe(2000, &"c".repeat(40), false)),
            false,
            9_000_000,
            false,
        ),
        (bundle("MERGED"), None, true, 1000, false),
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
    let context = bundle("OPEN");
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
