//! Golden replay of the PR list probes and refresh over `tests/fixtures/prlist.json` (the source of truth, edited by hand), and the refresh decisions and route with a scripted GitHub and a hand-moved clock.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unused_async_trait_impl,
    clippy::type_complexity,
    reason = "test code: a panic is the failure"
)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ob_gh::{
    FullRead, NotifAnswer, NotifState, NotifVerdict, PROBE_QUERY, PrListCache, PrListDeps,
    PrListKind, PrListService, Probe, RestReply, Served, combined_signature, handle_refresh_prlist,
    is_github_item, judge_notifs, keep_rows, mention_query, mentions_user, page_size_for,
    parse_mention_reply, parse_probe, read_notif_state, read_prlist, refresh_prlist,
    review_search_string, search_query, watched_keys, write_notif_state, write_prlist,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn fixtures() -> Value {
    serde_json::from_str(include_str!("fixtures/prlist.json")).unwrap()
}

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[test]
fn probes_read_as_the_typescript_ones_do() {
    for case in fixtures()["probes"].as_array().unwrap() {
        let got = match parse_probe(&parsed(case["reply"].as_str().unwrap())) {
            Ok(parsed) => json!({ "ok": { "signature": parsed.signature, "count": parsed.count } }),
            Err(err) => json!({ "error": err }),
        };
        assert_eq!(got, case["expected"], "{}", case["name"]);
    }
}

fn state_json(notif_state: &NotifState) -> Value {
    let mut owner = json!({ "nextAt": notif_state.next_at, "retryAt": notif_state.retry_at, "realAt": notif_state.real_at, "seen": notif_state.seen });
    if let Some(err) = &notif_state.etag {
        owner["etag"] = json!(err);
    }
    if let Some(last_modified) = &notif_state.last_modified {
        owner["lastModified"] = json!(last_modified);
    }
    owner
}

fn state_of(value: &Value) -> NotifState {
    NotifState {
        etag: value["etag"].as_str().map(str::to_owned),
        last_modified: value["lastModified"].as_str().map(str::to_owned),
        next_at: value["nextAt"].as_u64().unwrap(),
        retry_at: value["retryAt"].as_u64().unwrap(),
        real_at: value["realAt"].as_u64().unwrap(),
        seen: value["seen"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.as_str().unwrap().to_owned()))
            .collect(),
    }
}

#[test]
fn notification_replies_are_judged_as_the_typescript_code_does() {
    for case in fixtures()["verdicts"].as_array().unwrap() {
        let reply_json = &case["reply"];
        let reply = RestReply {
            status: u16::try_from(reply_json["status"].as_u64().unwrap()).unwrap(),
            headers: reply_json["headers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|head| {
                    (
                        head[0].as_str().unwrap().to_lowercase(),
                        head[1].as_str().unwrap().to_owned(),
                    )
                })
                .collect(),
            body: reply_json["body"].as_str().unwrap().to_owned(),
        };
        let watched: BTreeSet<String> = case["watched"]
            .as_array()
            .unwrap()
            .iter()
            .map(|word| word.as_str().unwrap().to_owned())
            .collect();
        let got = match judge_notifs(
            &reply,
            &state_of(&case["state"]),
            &watched,
            case["now"].as_u64().unwrap(),
        ) {
            NotifVerdict::Answer(NotifAnswer::Unchanged(signature)) => {
                json!({ "kind": "unchanged", "state": state_json(&signature) })
            }
            NotifVerdict::Answer(NotifAnswer::Changed { state, prs }) => {
                json!({ "kind": "changed", "state": state_json(&state), "prs": prs })
            }
            NotifVerdict::Unusable(reason) => json!({ "kind": "unusable", "reason": reason }),
        };
        assert_eq!(got, case["expected"], "{}", case["name"]);
    }
}

#[test]
fn watched_pr_urls_read_as_the_typescript_ones_do() {
    let fixture_set = fixtures();
    let urls: Vec<&str> = fixture_set["watched"]["urls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|url| url.as_str().unwrap())
        .collect();
    let mut want: Vec<String> = fixture_set["watched"]["expected"]
        .as_array()
        .unwrap()
        .iter()
        .map(|key| key.as_str().unwrap().to_owned())
        .collect();
    want.sort();
    assert_eq!(watched_keys(urls).into_iter().collect::<Vec<_>>(), want);
}

#[test]
fn mentions_are_found_as_the_typescript_code_finds_them() {
    let fixture_set = fixtures();
    for case in fixture_set["mentions"].as_array().unwrap() {
        let got = mentions_user(
            case["body"].as_str().unwrap(),
            case["login"].as_str().unwrap(),
        );
        assert_eq!(got, case["expected"].as_bool().unwrap(), "{}", case["name"]);
    }
    for case in fixture_set["mentionReplies"].as_array().unwrap() {
        let urls: Vec<String> = case["urls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|url| url.as_str().unwrap().to_owned())
            .collect();
        let got = match parse_mention_reply(
            &parsed(case["reply"].as_str().unwrap()),
            &urls,
            case["me"].as_str().unwrap(),
        ) {
            Ok(mentions) => {
                json!({ "ok": mentions.into_iter().map(|(url, at)| json!([url, at])).collect::<Vec<_>>() })
            }
            Err(err) => json!({ "error": err }),
        };
        assert_eq!(got, case["expected"], "{}", case["name"]);
    }
    for case in fixture_set["github"].as_array().unwrap() {
        assert_eq!(
            is_github_item(case["url"].as_str().unwrap()),
            case["expected"].as_bool().unwrap(),
            "{}",
            case["url"]
        );
    }
}

#[test]
fn queries_and_searches_are_the_typescript_text() {
    let text = &fixtures()["text"];
    assert_eq!(PROBE_QUERY, text["probeQuery"].as_str().unwrap());
    for case in text["mentionQuery"].as_array().unwrap() {
        assert_eq!(
            mention_query(usize::try_from(case["count"].as_u64().unwrap()).unwrap()),
            case["expected"].as_str().unwrap()
        );
    }
    for case in text["searchQuery"].as_array().unwrap() {
        let orgs: Vec<String> = case["orgs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|org| org.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(search_query(&orgs), case["expected"].as_str().unwrap());
    }
    for case in text["searchString"].as_array().unwrap() {
        assert_eq!(
            review_search_string(case["login"].as_str().unwrap(), case["org"].as_str()),
            case["expected"].as_str().unwrap()
        );
    }
    for case in text["pageSizes"].as_array().unwrap() {
        assert_eq!(
            page_size_for(usize::try_from(case["count"].as_u64().unwrap()).unwrap()),
            usize::try_from(case["expected"].as_u64().unwrap()).unwrap()
        );
    }
    let probes = [
        Probe {
            signature: "a".into(),
            count: 1,
        },
        Probe {
            signature: "b\nc".into(),
            count: 2,
        },
    ];
    assert_eq!(
        combined_signature(&probes),
        text["combined"].as_str().unwrap()
    );
}

const NOW: u64 = 10_000_000;
const MIN: u64 = 60_000;
const SEARCH: &str = "is:pr is:open author:@me sort:updated-desc";

fn row(number: u64) -> Value {
    json!({ "repo": "o/r", "number": number, "url": format!("https://github.com/o/r/pull/{number}") })
}

fn read_cache(rows: Vec<Value>, signature: &str, full_ago: u64) -> PrListCache {
    PrListCache {
        at: 1,
        rows,
        error: None,
        signature: Some(signature.into()),
        full_at: Some(NOW - full_ago),
        login: None,
    }
}

struct Fake {
    now: AtomicU64,
    cache: Mutex<HashMap<&'static str, PrListCache>>,
    notif: Mutex<NotifState>,
    sigs: Mutex<HashMap<String, (String, usize)>>,
    verdict: Mutex<Option<NotifVerdict>>,
    full: Mutex<Result<Vec<Value>, String>>,
    login: Mutex<Result<String, String>>,
    orgs: Mutex<Vec<String>>,
    conditional: AtomicBool,
    hinted: AtomicBool,
    paused: Mutex<Option<String>>,
    allow: AtomicBool,
    probes: AtomicUsize,
    explode: AtomicBool,
    log: Mutex<Vec<String>>,
}

#[derive(Clone)]
struct Deps(Arc<Fake>);

impl Fake {
    fn note(&self, what: String) {
        self.log.lock().unwrap().push(what);
    }

    fn events(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

impl PrListDeps for Deps {
    fn orgs(&self) -> Vec<String> {
        self.0.orgs.lock().unwrap().clone()
    }
    fn read_cache(&self, kind: PrListKind) -> PrListCache {
        self.0
            .cache
            .lock()
            .unwrap()
            .get(kind.name())
            .cloned()
            .unwrap_or_default()
    }
    fn write_cache(&self, kind: PrListKind, cache: &PrListCache) {
        self.0
            .cache
            .lock()
            .unwrap()
            .insert(kind.name(), cache.clone());
    }
    fn read_notif(&self) -> NotifState {
        self.0.notif.lock().unwrap().clone()
    }
    fn write_notif(&self, state: &NotifState) {
        self.0.note("write_notif".into());
        *self.0.notif.lock().unwrap() = state.clone();
    }
    fn conditional_poll(&self) -> bool {
        self.0.conditional.load(Ordering::SeqCst)
    }
    fn reconcile_ms(&self) -> u64 {
        5 * MIN
    }
    fn hinted(&self, _now: u64) -> bool {
        self.0.hinted.load(Ordering::SeqCst)
    }
    fn drop_hints(&self) {
        self.0.note("drop_hints".into());
    }
    async fn login(&self) -> Result<String, String> {
        self.0.login.lock().unwrap().clone()
    }
    async fn probe(&self, query: &str, forced: bool) -> Result<Probe, String> {
        self.0.note(format!("probe:{query}:{forced}"));
        let number = self.0.probes.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(5)).await;
        let scripted = self.0.sigs.lock().unwrap().get(query).cloned();
        let (signature, count) = scripted.unwrap_or_else(|| (format!("S{number}"), 3));
        Ok(Probe { signature, count })
    }
    async fn notifs(
        &self,
        state: &NotifState,
        watched: &BTreeSet<String>,
        _now: u64,
    ) -> NotifVerdict {
        self.0.note(format!(
            "notifs:{}",
            watched.iter().cloned().collect::<Vec<_>>().join(",")
        ));
        self.0
            .verdict
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| NotifVerdict::Answer(NotifAnswer::Unchanged(state.clone())))
    }
    async fn read_full(&self, req: &FullRead<'_>) -> Result<Vec<Value>, String> {
        self.0
            .note(format!("read_full:{:?}:{}", req.page_sizes, req.forced));
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert!(!self.0.explode.load(Ordering::SeqCst), "dependency blew up");
        self.0.full.lock().unwrap().clone()
    }
    fn with_gates(&self, cache: PrListCache) -> PrListCache {
        cache
    }
    async fn invalidate_named(&self, _rows: &[Value], keys: &[String]) {
        self.0.note(format!("invalidate:{}", keys.join(",")));
    }
    fn report(&self, what: &str, why: &str) {
        self.0.note(format!("report:{what}:{why}"));
    }
    fn paused(&self) -> Option<String> {
        self.0.paused.lock().unwrap().clone()
    }
    fn allow_forced(&self) -> bool {
        self.0.allow.load(Ordering::SeqCst)
    }
    fn observe(&self, text: &str) {
        self.0.note(format!("observe:{text}"));
    }
    fn now(&self) -> u64 {
        self.0.now.load(Ordering::SeqCst)
    }
}

fn rig() -> (Deps, Arc<Fake>) {
    let fake = Arc::new(Fake {
        now: AtomicU64::new(NOW),
        cache: Mutex::new(HashMap::new()),
        notif: Mutex::new(NotifState::default()),
        sigs: Mutex::new(HashMap::new()),
        verdict: Mutex::new(None),
        full: Mutex::new(Ok(vec![row(1)])),
        login: Mutex::new(Ok("me".into())),
        orgs: Mutex::new(Vec::new()),
        conditional: AtomicBool::new(false),
        hinted: AtomicBool::new(false),
        paused: Mutex::new(None),
        allow: AtomicBool::new(false),
        probes: AtomicUsize::new(0),
        explode: AtomicBool::new(false),
        log: Mutex::new(Vec::new()),
    });
    (Deps(Arc::clone(&fake)), fake)
}

fn seed(fake: &Fake, kind: PrListKind, cache: PrListCache) {
    fake.cache.lock().unwrap().insert(kind.name(), cache);
}

fn script(fake: &Fake, query: &str, signature: &str, count: usize) {
    fake.sigs
        .lock()
        .unwrap()
        .insert(query.into(), (signature.into(), count));
}

fn probe_event(forced: bool) -> String {
    format!("probe:{SEARCH}:{forced}")
}

#[tokio::test(start_paused = true)]
async fn a_first_refresh_probes_reads_in_full_and_stamps_the_list() {
    let (deps, fake) = rig();
    script(&fake, SEARCH, "S", 3);
    let got = refresh_prlist(&deps, PrListKind::Prs, NOW, false).await;
    let want = PrListCache {
        at: NOW,
        rows: vec![row(1)],
        error: None,
        signature: Some("S".into()),
        full_at: Some(NOW),
        login: None,
    };
    assert_eq!(got, want);
    assert_eq!(deps.read_cache(PrListKind::Prs), want);
    assert_eq!(
        fake.events(),
        [
            probe_event(false),
            "read_full:[8]:false".into(),
            "write_notif".into(),
            "drop_hints".into()
        ]
    );
    assert_eq!(fake.notif.lock().unwrap().real_at, NOW);
}

#[tokio::test(start_paused = true)]
async fn an_unchanged_probe_keeps_young_rows_and_only_moves_the_stamp() {
    let (deps, fake) = rig();
    script(&fake, SEARCH, "S", 3);
    seed(
        &fake,
        PrListKind::Prs,
        read_cache(vec![row(1), row(2)], "S", 2 * MIN),
    );
    let got = refresh_prlist(&deps, PrListKind::Prs, NOW, false).await;
    assert_eq!(
        got,
        PrListCache {
            at: NOW,
            ..read_cache(vec![row(1), row(2)], "S", 2 * MIN)
        }
    );
    assert_eq!(
        fake.events(),
        [
            probe_event(false),
            "write_notif".into(),
            "drop_hints".into()
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn reads_in_full_when_asked_or_old_or_changed_or_failed_or_hinted() {
    // (name, cache, probe signature, force, hinted, expect a full read)
    let table: [(&str, PrListCache, &str, bool, bool, bool); 6] = [
        (
            "same and young",
            read_cache(vec![row(1)], "S", MIN),
            "S",
            false,
            false,
            false,
        ),
        (
            "same but ten minutes old",
            read_cache(vec![row(1)], "S", 10 * MIN + 1),
            "S",
            false,
            false,
            true,
        ),
        (
            "a probe that moved",
            read_cache(vec![row(1)], "S", MIN),
            "T",
            false,
            false,
            true,
        ),
        (
            "the user's own refresh",
            read_cache(vec![row(1)], "S", MIN),
            "S",
            true,
            false,
            true,
        ),
        (
            "a webhook arrived",
            read_cache(vec![row(1)], "S", MIN),
            "S",
            false,
            true,
            true,
        ),
        (
            "the last read failed",
            PrListCache {
                error: Some("boom".into()),
                ..read_cache(vec![row(1)], "S", MIN)
            },
            "S",
            false,
            false,
            true,
        ),
    ];
    for (name, cache, sig, force, hinted, full) in table {
        let (deps, fake) = rig();
        script(&fake, SEARCH, sig, 3);
        fake.hinted.store(hinted, Ordering::SeqCst);
        seed(&fake, PrListKind::Prs, cache);
        refresh_prlist(&deps, PrListKind::Prs, NOW, force).await;
        let read = fake
            .events()
            .iter()
            .any(|event| event.starts_with("read_full"));
        assert_eq!(read, full, "{name}");
        if force {
            assert!(
                fake.events().contains(&probe_event(true)),
                "{name}: the probe is forced too"
            );
        }
    }
}

#[test]
fn rows_are_kept_only_while_probe_age_and_health_agree() {
    let old = read_cache(vec![], "S", 0);
    let table = [
        (old.clone(), "S", NOW, true),
        (old.clone(), "T", NOW, false),
        (old.clone(), "S", NOW + 10 * MIN - 1, true),
        (old.clone(), "S", NOW + 10 * MIN, false),
        (old.clone(), "S", NOW - 10 * MIN, true),
        (old.clone(), "S", NOW - 10 * MIN - 1, false),
        (
            PrListCache {
                error: Some("x".into()),
                ..old.clone()
            },
            "S",
            NOW,
            false,
        ),
        (
            PrListCache {
                full_at: None,
                ..old
            },
            "S",
            NOW,
            false,
        ),
    ];
    for (index, (cache, sig, now, want)) in table.into_iter().enumerate() {
        assert_eq!(keep_rows(&cache, sig, now), want, "case {index}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_quiet_feed_lets_the_rows_stand_with_no_probe() {
    let (deps, fake) = rig();
    fake.conditional.store(true, Ordering::SeqCst);
    *fake.notif.lock().unwrap() = NotifState {
        real_at: NOW - MIN,
        ..NotifState::default()
    };
    let next = NotifState {
        next_at: NOW + MIN,
        real_at: NOW - MIN,
        ..NotifState::default()
    };
    *fake.verdict.lock().unwrap() =
        Some(NotifVerdict::Answer(NotifAnswer::Unchanged(next.clone())));
    seed(
        &fake,
        PrListKind::Prs,
        read_cache(vec![row(1)], "S", 2 * MIN),
    );
    let got = refresh_prlist(&deps, PrListKind::Prs, NOW, false).await;
    assert_eq!(
        got,
        PrListCache {
            at: NOW,
            ..read_cache(vec![row(1)], "S", 2 * MIN)
        }
    );
    assert_eq!(fake.events(), ["notifs:o/r#1", "write_notif"]);
    assert_eq!(*fake.notif.lock().unwrap(), next);
}

#[tokio::test(start_paused = true)]
async fn a_quiet_feed_does_not_stand_in_for_a_probe_for_ever() {
    let (deps, fake) = rig();
    fake.conditional.store(true, Ordering::SeqCst);
    *fake.notif.lock().unwrap() = NotifState {
        real_at: NOW - 6 * MIN,
        ..NotifState::default()
    };
    *fake.verdict.lock().unwrap() = Some(NotifVerdict::Answer(NotifAnswer::Unchanged(
        fake.notif.lock().unwrap().clone(),
    )));
    script(&fake, SEARCH, "S", 3);
    seed(
        &fake,
        PrListKind::Prs,
        read_cache(vec![row(1)], "S", 2 * MIN),
    );
    refresh_prlist(&deps, PrListKind::Prs, NOW, false).await;
    assert_eq!(
        fake.events(),
        [
            "notifs:o/r#1".to_owned(),
            probe_event(false),
            "write_notif".into(),
            "drop_hints".into()
        ]
    );
    assert_eq!(fake.notif.lock().unwrap().real_at, NOW);
}

#[tokio::test(start_paused = true)]
async fn a_notification_for_a_listed_pr_drops_the_server_caches_and_forces_the_read() {
    let (deps, fake) = rig();
    fake.conditional.store(true, Ordering::SeqCst);
    *fake.verdict.lock().unwrap() = Some(NotifVerdict::Answer(NotifAnswer::Changed {
        state: NotifState {
            next_at: NOW + MIN,
            ..NotifState::default()
        },
        prs: vec!["o/r#1".into()],
    }));
    script(&fake, SEARCH, "S", 3);
    seed(&fake, PrListKind::Prs, read_cache(vec![row(1)], "S", MIN));
    refresh_prlist(&deps, PrListKind::Prs, NOW, false).await;
    assert_eq!(
        fake.events(),
        [
            "notifs:o/r#1".to_owned(),
            "invalidate:o/r#1".into(),
            probe_event(false),
            "read_full:[8]:false".into(),
            "write_notif".into(),
            "drop_hints".into()
        ]
    );
    assert_eq!(fake.notif.lock().unwrap().next_at, NOW + MIN);
}

#[tokio::test(start_paused = true)]
async fn an_unusable_feed_backs_off_ten_minutes_and_the_old_probe_runs() {
    let (deps, fake) = rig();
    fake.conditional.store(true, Ordering::SeqCst);
    *fake.verdict.lock().unwrap() = Some(NotifVerdict::Unusable("HTTP 403".into()));
    script(&fake, SEARCH, "S", 3);
    seed(&fake, PrListKind::Prs, read_cache(vec![row(1)], "S", MIN));
    refresh_prlist(&deps, PrListKind::Prs, NOW, false).await;
    assert_eq!(
        fake.events(),
        [
            "notifs:o/r#1".to_owned(),
            "write_notif".into(),
            "report:notifications probe:notifications probe unusable: HTTP 403".into(),
            probe_event(false),
            "write_notif".into(),
            "drop_hints".into()
        ]
    );
    let kept = fake.notif.lock().unwrap().clone();
    assert_eq!((kept.retry_at, kept.real_at), (NOW + 10 * MIN, NOW));
    fake.log.lock().unwrap().clear();
    refresh_prlist(&deps, PrListKind::Prs, NOW + MIN, false).await;
    assert!(
        !fake
            .events()
            .iter()
            .any(|event| event.starts_with("notifs")),
        "no feed call while backing off"
    );
}

#[tokio::test(start_paused = true)]
async fn the_feed_is_not_asked_when_off_or_when_it_cannot_match_every_open_pr() {
    let merged = json!({ "repo": "x/y", "number": 9, "url": "not a url", "merged": true });
    let foreign =
        json!({ "repo": "o/r", "number": 2, "url": "https://ghe.example.com/o/r/issues/2" });
    let cases = [
        ("off", false, vec![row(1)]),
        ("a url it cannot match", true, vec![row(1), foreign]),
        ("nothing open", true, vec![merged.clone()]),
    ];
    for (name, on, rows) in cases {
        let (deps, fake) = rig();
        fake.conditional.store(on, Ordering::SeqCst);
        script(&fake, SEARCH, "S", 3);
        seed(&fake, PrListKind::Prs, read_cache(rows, "S", MIN));
        refresh_prlist(&deps, PrListKind::Prs, NOW, false).await;
        assert!(
            !fake
                .events()
                .iter()
                .any(|event| event.starts_with("notifs")),
            "{name}"
        );
    }
    let (deps, fake) = rig();
    fake.conditional.store(true, Ordering::SeqCst);
    *fake.verdict.lock().unwrap() = Some(NotifVerdict::Answer(NotifAnswer::Unchanged(
        NotifState::default(),
    )));
    seed(
        &fake,
        PrListKind::Prs,
        read_cache(vec![merged, row(1)], "S", MIN),
    );
    script(&fake, SEARCH, "S", 3);
    refresh_prlist(&deps, PrListKind::Prs, NOW, false).await;
    assert_eq!(
        fake.events()[0],
        "notifs:o/r#1",
        "a merged row is not watched"
    );
}

#[tokio::test(start_paused = true)]
async fn a_failed_read_keeps_the_rows_records_the_error_and_leaves_the_feed_unhandled() {
    let (deps, fake) = rig();
    script(&fake, SEARCH, "T", 3);
    *fake.full.lock().unwrap() = Err("GitHub returned HTTP 502: bad gateway".into());
    seed(&fake, PrListKind::Prs, read_cache(vec![row(1)], "S", MIN));
    let got = refresh_prlist(&deps, PrListKind::Prs, NOW, false).await;
    assert_eq!(
        got,
        PrListCache {
            at: NOW,
            error: Some("GitHub returned HTTP 502: bad gateway".into()),
            ..read_cache(vec![row(1)], "S", MIN)
        }
    );
    assert_eq!(
        fake.events(),
        [probe_event(false), "read_full:[8]:false".into()]
    );
    assert_eq!(*fake.notif.lock().unwrap(), NotifState::default());
}

#[tokio::test(start_paused = true)]
async fn reviews_probe_each_owner_and_size_the_read_by_its_count() {
    let (deps, fake) = rig();
    *fake.orgs.lock().unwrap() = vec!["a".into(), "b".into()];
    script(&fake, &review_search_string("me", Some("a")), "A", 3);
    script(&fake, &review_search_string("me", Some("b")), "B", 60);
    let got = refresh_prlist(&deps, PrListKind::Reviews, NOW, false).await;
    assert_eq!(got.signature.as_deref(), Some("A\n--\nB"));
    assert_eq!(
        fake.events(),
        [
            "probe:is:pr is:open archived:false review-requested:me org:a sort:updated-desc:false",
            "probe:is:pr is:open archived:false review-requested:me org:b sort:updated-desc:false",
            "read_full:[8, 50]:false"
        ]
    );
    // the login the read searched for is kept with the list, for a pane that must not ask gh
    assert_eq!(got.login.as_deref(), Some("me"));
    assert_eq!(
        deps.read_cache(PrListKind::Reviews).login.as_deref(),
        Some("me")
    );
    *fake.login.lock().unwrap() = Err("no token".into());
    let failed = refresh_prlist(&deps, PrListKind::Reviews, NOW + 1, false).await;
    assert_eq!(failed.error.as_deref(), Some("no token"));
    assert_eq!(failed.login.as_deref(), Some("me"));
}

/// GraphQL points an hour: one point per probe, a refresh every 30 s, nothing else moving.
async fn probes_in_an_hour(conditional: bool) -> (usize, usize) {
    let (deps, fake) = rig();
    fake.conditional.store(conditional, Ordering::SeqCst);
    script(&fake, SEARCH, "S", 3);
    for tick in 0..120 {
        refresh_prlist(&deps, PrListKind::Prs, NOW + tick * 30_000, false).await;
    }
    let events = fake.events();
    let count = |prefix: &str| {
        events
            .iter()
            .filter(|event| event.starts_with(prefix))
            .count()
    };
    (count("probe:"), count("read_full:"))
}

#[tokio::test(start_paused = true)]
async fn a_quiet_hour_costs_a_probe_every_reconcile_not_every_refresh() {
    assert_eq!(
        probes_in_an_hour(true).await,
        (12, 6),
        "with the feed: probes, full reads"
    );
    assert_eq!(
        probes_in_an_hour(false).await,
        (120, 6),
        "without it: a probe per refresh"
    );
}

#[test]
fn state_and_lists_round_trip_on_disk_in_the_shared_files() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_notif_state(dir.path()), NotifState::default());
    let state = NotifState {
        etag: Some("\"a\"".into()),
        last_modified: None,
        next_at: 7,
        retry_at: 8,
        real_at: 9,
        seen: BTreeMap::from([("o/r#1".to_owned(), "2026-03-01T00:00:00Z".to_owned())]),
    };
    write_notif_state(dir.path(), &state).unwrap();
    assert_eq!(read_notif_state(dir.path()), state);
    let text = std::fs::read_to_string(dir.path().join("notif-probe.json")).unwrap();
    assert_eq!(
        text,
        "{\"etag\":\"\\\"a\\\"\",\"nextAt\":7,\"retryAt\":8,\"realAt\":9,\"seen\":{\"o/r#1\":\"2026-03-01T00:00:00Z\"}}\n"
    );
    std::fs::write(dir.path().join("notif-probe.json"), "[1]").unwrap();
    assert_eq!(read_notif_state(dir.path()), NotifState::default());

    assert_eq!(
        read_prlist(dir.path(), PrListKind::Prs),
        PrListCache::default()
    );
    let cache = PrListCache {
        at: 5,
        rows: vec![json!({ "n": 1 })],
        error: None,
        signature: Some("S".into()),
        full_at: Some(4),
        login: Some("me".into()),
    };
    write_prlist(dir.path(), PrListKind::Prs, &cache).unwrap();
    assert_eq!(read_prlist(dir.path(), PrListKind::Prs), cache);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("prlist-prs.json")).unwrap(),
        "{\n  \"at\": 5,\n  \"rows\": [\n    {\n      \"n\": 1\n    }\n  ],\n  \"signature\": \"S\",\n  \"fullAt\": 4,\n  \"login\": \"me\"\n}\n"
    );
}

fn svc() -> (PrListService<Deps>, Arc<Fake>) {
    let (deps, fake) = rig();
    (PrListService::new(deps), fake)
}

#[tokio::test(start_paused = true)]
async fn callers_together_share_one_refresh_then_the_ttl_answers() {
    let (svc, fake) = svc();
    let (first, second) = tokio::join!(
        svc.refresh(PrListKind::Prs, false),
        svc.refresh(PrListKind::Prs, false)
    );
    assert_eq!(
        (first.unwrap().0, second.unwrap().0),
        (Served::Fresh, Served::Shared)
    );
    assert_eq!(fake.probes.load(Ordering::SeqCst), 1);
    assert_eq!(
        svc.refresh(PrListKind::Prs, false).await.unwrap().0,
        Served::Hit
    );
    fake.now.store(NOW + 30_000, Ordering::SeqCst);
    assert_eq!(
        svc.refresh(PrListKind::Prs, false).await.unwrap().0,
        Served::Fresh
    );
    assert_eq!(fake.probes.load(Ordering::SeqCst), 2);
    let (f1, f2) = tokio::join!(
        svc.refresh(PrListKind::Reviews, false),
        svc.refresh(PrListKind::Reviews, true)
    );
    assert_eq!(
        (f1.unwrap().0, f2.unwrap().0),
        (Served::Fresh, Served::Fresh)
    );
    assert_eq!(
        fake.probes.load(Ordering::SeqCst),
        4,
        "a forced refresh reads after the one out, not joined to it"
    );
}

#[tokio::test(start_paused = true)]
async fn forced_callers_share_the_one_forced_read_queued_behind_the_flight() {
    let (svc, fake) = svc();
    let (plain, f1, f2, f3) = tokio::join!(
        svc.refresh(PrListKind::Prs, false),
        svc.refresh(PrListKind::Prs, true),
        svc.refresh(PrListKind::Prs, true),
        svc.refresh(PrListKind::Prs, true)
    );
    assert_eq!(
        (
            plain.unwrap().0,
            f1.unwrap().0,
            f2.unwrap().0,
            f3.unwrap().0
        ),
        (Served::Fresh, Served::Fresh, Served::Shared, Served::Shared)
    );
    assert_eq!(
        fake.probes.load(Ordering::SeqCst),
        2,
        "one read for the flight, one for all three forced presses"
    );
}

#[tokio::test(start_paused = true)]
async fn a_read_that_panics_fails_the_flight_instead_of_orphaning_it() {
    let (svc, fake) = svc();
    fake.explode.store(true, Ordering::SeqCst);
    let err = svc.refresh(PrListKind::Prs, false).await.unwrap_err();
    assert_eq!(err, "read aborted");
    fake.explode.store(false, Ordering::SeqCst);
    fake.now.store(NOW + 20_000, Ordering::SeqCst);
    assert_eq!(
        svc.refresh(PrListKind::Prs, false).await.unwrap().0,
        Served::Fresh,
        "the next read starts after the back-off and is not stuck behind the dead one"
    );
}

#[tokio::test(start_paused = true)]
async fn a_failed_refresh_serves_the_last_value_and_backs_off() {
    let (svc, fake) = svc();
    svc.refresh(PrListKind::Prs, false).await.unwrap();
    *fake.full.lock().unwrap() = Err("boom".into());
    fake.now.store(NOW + 40_000, Ordering::SeqCst);
    let first = svc.refresh(PrListKind::Prs, false).await.unwrap();
    assert_eq!((first.0, first.1.as_deref()), (Served::Stale, Some("boom")));
    assert!(
        fake.events().contains(&"observe:boom".to_owned()),
        "the failure feeds the rate gate"
    );
    let probes = fake.probes.load(Ordering::SeqCst);
    fake.now.store(NOW + 50_000, Ordering::SeqCst);
    let held = svc.refresh(PrListKind::Prs, false).await.unwrap();
    assert_eq!((held.0, held.1.as_deref()), (Served::Stale, Some("boom")));
    assert_eq!(
        fake.probes.load(Ordering::SeqCst),
        probes,
        "no read inside the back-off"
    );
    fake.now.store(NOW + 56_000, Ordering::SeqCst);
    svc.refresh(PrListKind::Prs, false).await.unwrap();
    assert_eq!(fake.probes.load(Ordering::SeqCst), probes + 1);
    let (empty, _) = svc_failing();
    assert_eq!(
        empty.refresh(PrListKind::Prs, false).await.unwrap_err(),
        "boom"
    );
}

fn svc_failing() -> (PrListService<Deps>, Arc<Fake>) {
    let (svc, fake) = svc();
    *fake.full.lock().unwrap() = Err("boom".into());
    (svc, fake)
}

#[tokio::test(start_paused = true)]
async fn a_pause_refuses_the_refresh_unless_the_user_forces_it_past_once() {
    let (svc, fake) = svc();
    *fake.paused.lock().unwrap() = Some("GitHub rate limit reached until 10:00:00 UTC".into());
    assert_eq!(
        svc.refresh(PrListKind::Prs, false).await.unwrap_err(),
        "GitHub rate limit reached until 10:00:00 UTC"
    );
    assert_eq!(fake.probes.load(Ordering::SeqCst), 0);
    assert!(
        svc.refresh(PrListKind::Prs, true).await.is_err(),
        "the gate has not let a forced one through"
    );
    fake.allow.store(true, Ordering::SeqCst);
    assert_eq!(
        svc.refresh(PrListKind::Prs, true).await.unwrap().0,
        Served::Fresh
    );
    assert!(fake.events().contains(&probe_event(true)));
}

#[tokio::test(start_paused = true)]
async fn the_route_answers_with_how_it_was_served() {
    let (svc, fake) = svc();
    assert!(
        handle_refresh_prlist(&svc, "/refresh/prlist/other", false)
            .await
            .is_none()
    );
    assert!(
        handle_refresh_prlist(&svc, "/refresh/top/x", false)
            .await
            .is_none()
    );
    assert_eq!(
        handle_refresh_prlist(&svc, "/refresh/prlist/prs", false).await,
        Some((200, json!({ "served": "fresh" })))
    );
    assert_eq!(
        handle_refresh_prlist(&svc, "/refresh/prlist/prs", false).await,
        Some((200, json!({ "served": "hit" })))
    );
    *fake.full.lock().unwrap() = Err("boom".into());
    assert_eq!(
        handle_refresh_prlist(&svc, "/refresh/prlist/prs", true).await,
        Some((200, json!({ "served": "stale", "error": "boom" })))
    );
    assert_eq!(
        handle_refresh_prlist(&svc, "/refresh/prlist/reviews", false).await,
        Some((502, json!({ "error": "boom" })))
    );
}
