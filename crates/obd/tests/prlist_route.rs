//! `POST /refresh/prlist/*` over a real daemon socket, with a scripted GitHub in place of the network and a hand-moved clock:
//! what is served, what is read, which files are written and which keys are published.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use ob_ghcli::RateGate;
use ob_provider_github_run::{
    GhError, GraphQl, NotifSource, PROBE_QUERY, PrListService, RestReply, detail_graphql,
    review_detail_query,
};
use obd::daemon::{Config, Daemon};
use obd::events::EventStream;
use obd::files::meta_dir;
use obd::handler::Core;
use obd::prlist_run::{LiveDeps, PrListHandle};
use obd::silence_run::SilenceHandle;
use obd::version::BuildId;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::UnixStream;

type Res<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// A lock whose holder panicked still holds a usable value in a test.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The old probe alone: with the notification feed on, a quiet one stands in for it.
const NO_FEED: &str = "watch:\n  conditional-poll: false\n";
const T0: u64 = 1_800_000_000_000;
const SEC: u64 = 1_000;

/// A GitHub that answers each query by its text and counts them by label.
struct Fake {
    calls: Mutex<Vec<&'static str>>,
    fail: AtomicBool,
    /// The probe's `updatedAt`: moving it moves the signature.
    updated: Mutex<String>,
    /// The open PR's rollup state and checks.
    rollup: Mutex<Value>,
    notif: Mutex<RestReply>,
}

impl Fake {
    fn count(&self, label: &str) -> usize {
        locked(&self.calls)
            .iter()
            .filter(|item| **item == label)
            .count()
    }
}

fn notif_reply(status: u16, body: &str) -> RestReply {
    RestReply {
        status,
        headers: vec![
            ("x-poll-interval".into(), "60".into()),
            ("etag".into(), "\"e1\"".into()),
        ],
        body: body.into(),
    }
}

fn pr_node() -> Value {
    json!({ "url": "https://github.com/o/r/pull/1", "number": 1, "title": "t", "state": "OPEN", "updatedAt": "2026-12-01T00:00:00Z",
        "repository": { "nameWithOwner": "o/r" }, "author": { "login": "me" }, "isDraft": false })
}

#[derive(Clone)]
struct Shared(Arc<Fake>);

impl Shared {
    fn read(&self, path: &str) -> RestReply {
        if path == "/user" {
            locked(&self.0.calls).push("user");
            return notif_reply(200, r#"{"login":"me"}"#);
        }
        locked(&self.0.calls).push("notifs");
        locked(&self.0.notif).clone()
    }

    fn answer(&self, query: &str) -> Result<Value, GhError> {
        let func = &self.0;
        let label = if query.contains("resource(url") {
            "mentions"
        } else if query == PROBE_QUERY {
            "probe"
        } else if query.contains("recent:search") {
            "search"
        } else if query == detail_graphql() {
            "details"
        } else if query == review_detail_query() {
            "review-details"
        } else {
            "reviews"
        };
        locked(&func.calls).push(label);
        if func.fail.load(Ordering::SeqCst) {
            return Err(GhError::Http {
                status: 502,
                body: "bad gateway".into(),
            });
        }
        Ok(match label {
            "probe" => {
                let at = locked(&func.updated).clone();
                json!({ "data": { "search": { "nodes": [{ "id": "PR_1", "url": "https://github.com/o/r/pull/1", "updatedAt": at }] } } })
            }
            "review-details" => json!({ "data": { "nodes": [] } }),
            "search" => {
                json!({ "data": { "search": { "nodes": [{ "id": "PR_1" }] }, "recent": { "nodes": [] } } })
            }
            "mentions" => json!({ "data": {
                "m0": { "comments": { "nodes": [
                    { "author": { "login": "them" }, "body": "ping @me", "createdAt": "2026-12-01T10:00:00Z", "publishedAt": null },
                    { "author": { "login": "them" }, "body": "later @ME", "createdAt": "2026-12-02T10:00:00Z", "publishedAt": null },
                    { "author": { "login": "me" }, "body": "@me myself", "createdAt": "2026-12-03T10:00:00Z", "publishedAt": null }
                ] } },
                "m1": null
            } }),
            "details" => {
                let mut node = pr_node();
                if let Some(map) = node.as_object_mut() {
                    map.insert("commits".into(), json!({ "nodes": [{ "commit": { "statusCheckRollup": locked(&func.rollup).clone() } }] }));
                }
                json!({ "data": { "nodes": [node] } })
            }
            _ => json!({ "data": { "search": { "nodes": [] } } }),
        })
    }
}

impl GraphQl for Shared {
    fn query(
        &self,
        query: &str,
        _vars: &Value,
        _forced: bool,
    ) -> impl Future<Output = Result<Value, GhError>> + Send {
        std::future::ready(self.answer(query))
    }
}

impl NotifSource for Shared {
    fn get(
        &self,
        path: &str,
        _headers: &[(&str, &str)],
    ) -> impl Future<Output = Result<RestReply, GhError>> + Send {
        std::future::ready(Ok(self.read(path)))
    }
}

struct Rig {
    dir: tempfile::TempDir,
    fake: Arc<Fake>,
    now: Arc<AtomicU64>,
    core: Arc<Core>,
    sock: PathBuf,
    events: EventStream,
    task: tokio::task::JoinHandle<()>,
}

impl Rig {
    async fn new(config: &str) -> Res<Self> {
        // a short path: a unix socket path must fit `sockaddr_un`
        let dir = tempfile::Builder::new().prefix("obd").tempdir_in("/tmp")?;
        std::fs::write(dir.path().join("config.yml"), config)?;
        std::fs::create_dir_all(meta_dir(dir.path()))?;
        let fake = Arc::new(Fake {
            calls: Mutex::new(Vec::new()),
            fail: AtomicBool::new(false),
            updated: Mutex::new("2026-12-01T00:00:00Z".into()),
            rollup: Mutex::new(json!({ "state": "SUCCESS" })),
            notif: Mutex::new(notif_reply(304, "")),
        });
        let now = Arc::new(AtomicU64::new(T0));
        let clock: ob_ghcli::Clock = {
            let now = Arc::clone(&now);
            Arc::new(move || now.load(Ordering::SeqCst))
        };
        let cfg = Config {
            root: dir.path().to_path_buf(),
            stem: "obd".into(),
            id: BuildId {
                version: "v1".into(),
                build_time: None,
            },
            pid: 100,
            uid: 1000,
            runtime_dir: dir.path().to_path_buf(),
            upstream: None,
            worker_file: None,
            passes: Vec::new(),
            watch: None,
        };
        let daemon =
            Daemon::start(&cfg, |_| true, SystemTime::now())?.ok_or("the daemon did not start")?;
        let core = daemon.core();
        let deps = LiveDeps::new(
            Shared(Arc::clone(&fake)),
            Arc::new(RateGate::new(Arc::clone(&clock))),
            clock,
            dir.path().to_path_buf(),
            None,
        )
        .with_lists(core.prlists().clone());
        let service = PrListService::new(deps);
        let log = ob_automation::root_log(dir.path(), &dir.path().join(".overbridge"));
        core.set_silence(SilenceHandle::new(service.clone(), log));
        core.set_prlist(PrListHandle::new(service));
        let mut events = core.events().subscribe(Duration::from_secs(3600), None);
        // the hello, connected and snapshot frames
        events.next().await.ok_or("no hello frame")?;
        events.next().await.ok_or("no connected frame")?;
        events.next().await.ok_or("no snapshot frame")?;
        let task = tokio::spawn(daemon.run(std::future::pending()));
        Ok(Self {
            dir,
            fake,
            now,
            core,
            sock: cfg.sock(),
            events,
            task,
        })
    }

    async fn post(&self, target: &str) -> Res<(u16, Value)> {
        self.post_body(target, "").await
    }

    async fn post_body(&self, target: &str, body: &str) -> Res<(u16, Value)> {
        self.send("POST", target, body).await
    }

    async fn list(&self, kind: &str) -> Res<Value> {
        let (status, body) = self
            .send("GET", &format!("/view/prlist/{kind}"), "")
            .await?;

        assert_eq!(status, 200);
        Ok(body)
    }

    async fn send(&self, method: &str, target: &str, body: &str) -> Res<(u16, Value)> {
        let mut text = UnixStream::connect(&self.sock).await?;
        let req = format!(
            "{method} {target} HTTP/1.1\r\nhost: x\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        text.write_all(req.as_bytes()).await?;
        let mut raw = String::new();
        text.read_to_string(&mut raw).await?;
        let status = raw.split(' ').nth(1).ok_or("no status line")?.parse()?;
        let body = raw.split("\r\n\r\n").nth(1).unwrap_or_default();
        Ok((status, serde_json::from_str(body).unwrap_or(Value::Null)))
    }

    fn advance(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }

    fn meta(&self) -> PathBuf {
        meta_dir(self.dir.path())
    }

    fn file(&self, name: &str) -> Res<Value> {
        Ok(serde_json::from_str(&std::fs::read_to_string(
            self.meta().join(name),
        )?)?)
    }

    /// The keys published since the last call: a marker goes through the hub after them.
    async fn published(&mut self) -> Res<Vec<String>> {
        self.core.events().publish("marker");
        let mut keys = Vec::new();
        loop {
            let frame = String::from_utf8(
                self.events
                    .next()
                    .await
                    .ok_or("event stream closed")?
                    .to_vec(),
            )?;
            let key = frame
                .split("\"key\":\"")
                .nth(1)
                .ok_or("a frame without a key")?
                .split('"')
                .next()
                .ok_or("an empty key")?
                .to_owned();
            if key == "marker" {
                return Ok(keys);
            }
            keys.push(key);
        }
    }

    fn stop(self) {
        self.task.abort();
    }
}

fn labels(result: &Rig) -> Vec<&'static str> {
    locked(&result.fake.calls).clone()
}

#[tokio::test]
async fn a_first_refresh_reads_in_full_stores_the_list_and_publishes_both_keys() -> Res {
    let mut result = Rig::new("").await?;
    let (status, body) = result.post("/refresh/prlist/prs").await?;
    assert_eq!((status, body), (200, json!({ "served": "fresh" })));
    assert_eq!(labels(&result), ["probe", "search", "details"]);
    assert_eq!(
        result.published().await?,
        ["prlist:prs", "prs:prs", "work-index", "sidebar"]
    );

    let list = result.list("prs").await?;
    assert_eq!(list["at"], T0);
    assert_eq!(list["fullAt"], T0);
    assert_eq!(
        list["signature"],
        "https://github.com/o/r/pull/1 2026-12-01T00:00:00Z  "
    );
    assert_eq!(list["rows"][0]["url"], "https://github.com/o/r/pull/1");
    assert_eq!(list["rows"][0]["seenAt"], "2027-01-15T08:00:00.000Z");
    assert_eq!(result.file("notif-probe.json")?["realAt"], T0);
    result.stop();
    Ok(())
}

#[tokio::test]
async fn a_second_refresh_inside_the_ttl_is_a_hit_that_reads_and_publishes_nothing() -> Res {
    let mut result = Rig::new("").await?;
    result.post("/refresh/prlist/prs").await?;
    result.published().await?;
    result.advance(10 * SEC);
    let (status, body) = result.post("/refresh/prlist/prs").await?;
    assert_eq!((status, body), (200, json!({ "served": "hit" })));
    assert_eq!(labels(&result).len(), 3);
    assert_eq!(result.published().await?, Vec::<String>::new());
    result.stop();
    Ok(())
}

#[tokio::test]
async fn after_the_ttl_an_unchanged_probe_keeps_the_rows_and_a_changed_one_or_force_reads_again()
-> Res {
    let mut result = Rig::new(NO_FEED).await?;
    result.post("/refresh/prlist/prs").await?;
    result.advance(31 * SEC);
    let (_, body) = result.post("/refresh/prlist/prs").await?;
    assert_eq!(body, json!({ "served": "fresh" }));
    assert_eq!(
        result.fake.count("search"),
        1,
        "the probe matched, so the rows stand"
    );
    assert_eq!(
        (
            result.fake.count("probe"),
            result.list("prs").await?["at"].as_u64()
        ),
        (2, Some(T0 + 31 * SEC))
    );

    result.advance(31 * SEC);
    *locked(&result.fake.updated) = "2026-12-02T00:00:00Z".into();
    result.post("/refresh/prlist/prs").await?;
    assert_eq!(
        result.fake.count("search"),
        2,
        "a probe that moved reads in full"
    );

    result.advance(31 * SEC);
    result.post("/refresh/prlist/prs?force=1").await?;
    assert_eq!(
        result.fake.count("search"),
        3,
        "the user's own refresh reads in full"
    );
    assert_eq!(
        result.published().await?.len(),
        16,
        "four reads, four keys each"
    );
    result.stop();
    Ok(())
}

#[tokio::test]
async fn a_failed_first_read_is_a_502_that_backs_off_until_the_user_forces_it() -> Res {
    let mut result = Rig::new("").await?;
    result.fake.fail.store(true, Ordering::SeqCst);
    let (status, body) = result.post("/refresh/prlist/prs").await?;
    assert_eq!(status, 502);
    assert_eq!(
        body,
        json!({ "error": "GitHub returned HTTP 502: bad gateway" })
    );
    assert_eq!(result.fake.count("probe"), 1);

    result.advance(5 * SEC);
    assert_eq!(result.post("/refresh/prlist/prs").await?.0, 502);
    assert_eq!(
        result.fake.count("probe"),
        1,
        "inside the back-off nothing is sent"
    );

    assert_eq!(result.post("/refresh/prlist/prs?force=1").await?.0, 502);
    assert_eq!(
        result.fake.count("probe"),
        2,
        "force goes through the back-off"
    );

    result.fake.fail.store(false, Ordering::SeqCst);
    let (status, body) = result.post("/refresh/prlist/prs?force=1").await?;
    assert_eq!((status, body), (200, json!({ "served": "fresh" })));
    assert_eq!(
        result.published().await?,
        ["prlist:prs", "prs:prs", "work-index", "sidebar"],
        "a failure publishes nothing"
    );
    assert_eq!(result.list("prs").await?["error"], Value::Null);
    result.stop();
    Ok(())
}

#[tokio::test]
async fn a_failure_after_a_good_read_serves_the_old_list_as_stale() -> Res {
    let mut result = Rig::new(NO_FEED).await?;
    result.post("/refresh/prlist/prs").await?;
    result.published().await?;
    result.advance(31 * SEC);
    result.fake.fail.store(true, Ordering::SeqCst);
    let (status, body) = result.post("/refresh/prlist/prs").await?;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({ "served": "stale", "error": "GitHub returned HTTP 502: bad gateway" })
    );
    assert_eq!(result.published().await?, Vec::<String>::new());
    let list = result.list("prs").await?;
    assert_eq!(list["error"], "GitHub returned HTTP 502: bad gateway");
    assert_eq!(
        list["rows"].as_array().unwrap().len(),
        1,
        "the old rows are kept"
    );
    result.stop();
    Ok(())
}

#[tokio::test]
async fn a_quiet_notification_feed_stands_in_for_the_probe_and_honours_the_poll_interval() -> Res {
    let mut result = Rig::new("").await?;
    result.post("/refresh/prlist/prs").await?;
    result.published().await?;

    result.advance(31 * SEC);
    let (_, body) = result.post("/refresh/prlist/prs").await?;
    assert_eq!(body, json!({ "served": "fresh" }));
    assert_eq!(
        (result.fake.count("notifs"), result.fake.count("probe")),
        (1, 1),
        "a 304 and no probe"
    );
    assert_eq!(
        result.file("notif-probe.json")?["nextAt"],
        T0 + 31 * SEC + 60 * SEC
    );

    result.advance(31 * SEC);
    result.post("/refresh/prlist/prs").await?;
    assert_eq!(
        result.fake.count("notifs"),
        1,
        "X-Poll-Interval has not elapsed"
    );

    result.advance(40 * SEC);
    *locked(&result.fake.notif) = notif_reply(
        200,
        r#"[{"updated_at":"2026-12-02T00:00:00Z","subject":{"url":"https://api.github.com/repos/o/r/pulls/1"},"repository":{"full_name":"o/r"}}]"#,
    );
    result.post("/refresh/prlist/prs").await?;
    assert_eq!(result.fake.count("notifs"), 2);
    assert_eq!(
        result.fake.count("search"),
        2,
        "a notification for a listed PR forces the full read"
    );
    assert_eq!(
        result.file("notif-probe.json")?["seen"]["o/r#1"],
        "2026-12-02T00:00:00Z"
    );
    result.stop();
    Ok(())
}

const WEBHOOKS: &str = "watch:\n  enabled: true\n  webhooks:\n    enabled: true\n";

#[tokio::test]
async fn a_webhook_hint_forces_the_full_read_and_is_dropped_once_it_is_stored() -> Res {
    let mut result = Rig::new(WEBHOOKS).await?;
    result.post("/refresh/prlist/prs").await?;
    result.advance(31 * SEC);
    let hint = format!(
        r#"{{"repo":"o/r","at":{},"numbers":[1],"event":"pull_request","delivery":"d1"}}"#,
        T0 + 20 * SEC
    );
    std::fs::write(result.meta().join("watch-hints.jsonl"), format!("{hint}\n")).unwrap();
    result.post("/refresh/prlist/prs").await?;
    assert_eq!(
        result.fake.count("search"),
        2,
        "the probe matched, the hint decided"
    );
    assert_eq!(
        result.fake.count("notifs"),
        0,
        "a hint skips the notification feed"
    );
    assert!(
        !result.meta().join("watch-hints.jsonl").exists()
            && !result.meta().join("watch-hints.jsonl.taken").exists()
    );
    result.published().await?;
    result.stop();
    Ok(())
}

#[tokio::test]
async fn the_reviews_list_asks_for_your_login_once_and_publishes_its_own_keys() -> Res {
    let mut result = Rig::new("").await?;
    let (_, body) = result.post("/refresh/prlist/reviews").await?;
    assert_eq!(body, json!({ "served": "fresh" }));
    result.advance(31 * SEC);
    result.post("/refresh/prlist/reviews").await?;
    assert_eq!(result.fake.count("user"), 1);
    assert_eq!(
        result.published().await?,
        [
            "prlist:reviews",
            "prs:reviews",
            "work-index",
            "prlist:reviews",
            "prs:reviews",
            "work-index"
        ]
    );
    assert_eq!(result.list("reviews").await?["rows"], json!([]));
    result.stop();
    Ok(())
}

#[tokio::test]
async fn ci_gates_of_the_root_config_turn_a_gated_pending_row_green() -> Res {
    let mut result = Rig::new("defaults:\n  ci:\n    gates: ['^deploy']\n").await?;
    *locked(&result.fake.rollup) = json!({ "state": "PENDING", "contexts": { "pageInfo": { "hasNextPage": false },
        "nodes": [{ "__typename": "CheckRun", "name": "Deploy prod", "status": "IN_PROGRESS", "conclusion": null }] } });
    result.post("/refresh/prlist/prs").await?;
    let row = &result.list("prs").await?["rows"][0];
    assert_eq!(
        (row["ci"].as_str(), row["gated"].as_bool()),
        (Some("success"), Some(true))
    );
    result.published().await?;
    result.stop();
    Ok(())
}

#[tokio::test]
async fn a_path_that_is_not_a_list_still_goes_where_it_went() -> Res {
    let result = Rig::new("").await?;
    // no upstream is fronted here, so anything obd does not answer is a 404, never a read
    assert_eq!(result.post("/refresh/prlist/nope").await?.0, 404);
    assert_eq!(labels(&result), Vec::<&str>::new());
    let _unused: &Path = result.dir.path();
    result.stop();
    Ok(())
}

const ITEM_A: &str = "https://github.com/o/r/pull/1";
const ITEM_B: &str = "https://github.com/o/r/issues/2";

#[tokio::test]
async fn the_mention_scan_finds_the_newest_mention_of_you_and_publishes_nothing() -> Res {
    let mut result = Rig::new("").await?;
    let body = json!({ "urls": [ITEM_A, ITEM_B] }).to_string();
    let (status, reply) = result.post_body("/refresh/silence", &body).await?;
    assert_eq!(
        (status, reply),
        (
            200,
            json!({ "mentions": { ITEM_A: "2026-12-02T10:00:00Z" } })
        )
    );
    assert_eq!(
        labels(&result),
        ["user", "mentions"],
        "one login lookup, one page for two URLs"
    );
    result.post_body("/refresh/silence", &body).await?;
    assert_eq!(result.fake.count("user"), 1, "the login is asked for once");
    assert_eq!(result.published().await?, Vec::<String>::new());
    result.stop();
    Ok(())
}

#[tokio::test]
async fn a_failed_mention_scan_is_a_502_with_the_reason_and_a_bad_body_is_a_400() -> Res {
    let result = Rig::new("").await?;
    result.fake.fail.store(true, Ordering::SeqCst);
    let body = json!({ "urls": [ITEM_A] }).to_string();
    let (status, reply) = result.post_body("/refresh/silence", &body).await?;
    assert_eq!(status, 502);
    assert_eq!(
        reply,
        json!({ "error": "GitHub returned HTTP 502: bad gateway", "scanned": false })
    );

    let (status, _) = result
        .post_body("/refresh/silence", "{\"urls\": 3}")
        .await?;
    assert_eq!(status, 400);
    assert_eq!(result.fake.count("mentions"), 1, "a bad body sends nothing");
    result.stop();
    Ok(())
}

#[tokio::test]
async fn a_restart_keeps_the_held_list() -> Res {
    let mut result = Rig::new("").await?;
    result.post("/refresh/prlist/prs").await?;
    result.published().await?;
    let restarted = obd::prlist_store::PrListStore::default();

    restarted.open(&result.meta());

    let list = restarted.get(ob_forge::PrListKind::Prs).ok_or("no list")?;
    assert_eq!((list.at, list.rows.len()), (T0, 1));
    result.stop();
    Ok(())
}

#[test]
fn the_first_start_takes_over_the_cache_files_an_older_build_wrote() -> Res {
    let dir = tempfile::tempdir()?;
    std::fs::write(
        dir.path().join("prlist-reviews.json"),
        r#"{"at":7,"rows":[{"url":"u"}]}"#,
    )?;
    let store = obd::prlist_store::PrListStore::default();

    store.open(dir.path());

    let list = store.get(ob_forge::PrListKind::Reviews).ok_or("no list")?;
    assert_eq!((list.at, list.rows.len()), (7, 1));
    Ok(())
}

#[tokio::test]
async fn a_handed_list_is_served_and_an_older_one_does_not_replace_it() -> Res {
    let mut result = Rig::new("").await?;
    let newer = json!({ "at": T0, "rows": [{ "url": "u" }] }).to_string();
    let older = json!({ "at": 1, "rows": [] }).to_string();

    let first = result
        .post_body("/refresh/prlist/prs/result", &newer)
        .await?;
    let second = result
        .post_body("/refresh/prlist/prs/result", &older)
        .await?;

    assert_eq!(
        (first, second),
        (
            (200, json!({ "served": T0, "rows": 1 })),
            (200, json!({ "served": 1, "rows": 0 }))
        )
    );
    assert_eq!(result.list("prs").await?["rows"], json!([{ "url": "u" }]));
    assert_eq!(
        result.published().await?,
        ["prlist:prs", "prs:prs", "work-index", "sidebar"]
    );
    assert_eq!(labels(&result), Vec::<&str>::new());
    result.stop();
    Ok(())
}
