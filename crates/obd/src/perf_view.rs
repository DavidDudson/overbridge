//! `GET /view/perf/<window>` and `GET /view/procs` answered in obd.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use ob_perf::gui::{perf_of, procs_of};
use ob_perf::{UsageSnapshot, Views, WINDOWS};
use ob_proc::usage::{GroupKind, Snapshot};
use ob_proto::gui::perf::{MAX_ROWS, Perf, PerfOverbridge, PerfProcPoint, ProcKind, Procs};
use ob_proto::gui::{CostBreakdown, Figure};
use serde::Serialize;
use serde_json::json;

use crate::checks_view;
use crate::events::Events;
use crate::handler::Reply;
use crate::perf_run::PerfHandle;
use crate::perf_thresholds;
use crate::view_extra::{self, PERF_MAX_AGE_MS};

const CHECKS: &str = "perf/checks";
const PROCS: &str = "procs";
const PERF: &str = "perf";
const STATS: &str = "stats";
const USAGE: &str = "usage";

/// Samples kept per workspace: ten minutes of the server's 10 s passes.
const SERIES: usize = 60;

#[derive(Debug, Default)]
pub(crate) struct UsageStore(Mutex<Kept>);

#[derive(Debug, Default)]
struct Kept {
    last: Option<Arc<Snapshot>>,
    /// In memory only, so a restarted server starts its graphs again.
    series: HashMap<String, VecDeque<PerfProcPoint>>,
}

impl UsageStore {
    pub(crate) fn keep(&self, snapshot: Snapshot) {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut before = std::mem::take(&mut kept.series);
        for group in &snapshot.groups {
            if group.kind != GroupKind::Workspace {
                continue;
            }
            let mut series = before.remove(&group.name).unwrap_or_default();
            series.push_back(PerfProcPoint {
                cpu_pct: Figure::from(group.cpu_percent),
                rss_kb: Figure::from(kb(group.rss_kb)),
                gpu_pct: group.gpu_percent.map(Figure::from),
            });
            if series.len() > SERIES {
                series.pop_front();
            }
            kept.series.insert(group.name.clone(), series);
        }
        kept.last = Some(Arc::new(snapshot));
    }

    pub(crate) fn last(&self) -> Option<Arc<Snapshot>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last
            .clone()
    }

    /// The last sample and the series that end with it, read together.
    fn procs(&self) -> Procs {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let seen: Option<UsageSnapshot> = kept
            .last
            .as_deref()
            .and_then(|snapshot| serde_json::to_value(snapshot).ok())
            .and_then(|value| serde_json::from_value(value).ok());
        let mut procs = procs_of(seen.as_ref(), None);
        for group in &mut procs.groups {
            if group.kind == ProcKind::Workspace
                && let Some(series) = kept.series.get(&group.name)
            {
                group.series = series.iter().copied().collect();
            }
        }

        procs
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a size in KB is far below 2^53"
)]
const fn kb(value: u64) -> f64 {
    value as f64
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Folded {
    text: Arc<str>,
    views: Arc<Views>,
    /// The `stats` reply body, built by the first request after a rebuild. Findings written since show after the next one.
    stats: Arc<Mutex<Option<String>>>,
    /// Each window's totals: read by the first request for a window, then again behind each rebuild.
    costs: Arc<Mutex<BTreeMap<&'static str, CostBreakdown>>>,
}

#[derive(Debug, Default)]
pub(crate) struct PerfViews(Mutex<Folded>);

impl PerfViews {
    pub(crate) fn keep(&self, text: String) -> Result<(), String> {
        let views = Views::parse(&text).map_err(|err| err.to_string())?;

        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *held = Folded {
            text: text.into(),
            views: Arc::new(views),
            stats: Arc::default(),
            costs: Arc::clone(&held.costs),
        };
        drop(held);

        Ok(())
    }

    /// Reads the totals of each window asked for so far; the held ones answer until then.
    pub(crate) fn reread_costs(&self, meta: &Path) {
        let costs = self.last().costs;
        let kept = || costs.lock().unwrap_or_else(PoisonError::into_inner);
        let asked: Vec<&'static str> = kept().keys().copied().collect();
        for window in asked {
            if let Some(found) = read_costs(meta, window) {
                kept().insert(window, found);
            }
        }
    }

    fn last(&self) -> Folded {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

fn stale(views: &Views) -> bool {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
    let max = std::time::Duration::from_millis(PERF_MAX_AGE_MS).as_secs_f64() * 1000.0;

    views.at.is_none_or(|at| now - at > max)
}

fn model(built: &impl Serialize) -> Reply {
    match serde_json::to_value(built) {
        Ok(value) => Reply::json(200, &value),
        Err(err) => Reply::json(502, &json!({ "error": err.to_string() })),
    }
}

async fn blocking<T: Send + 'static>(
    handle: &PerfHandle,
    work: impl FnOnce(&PerfHandle) -> T + Send + 'static,
) -> Option<T> {
    let handle = handle.clone();

    crate::meter::blocking("view", "perf".to_owned(), move || work(&handle))
        .await
        .ok()
}

/// Held views are served at once and a stale set rebuilds behind them; only a read with nothing
/// held waits.
async fn current(handle: &PerfHandle, events: &Events) -> Folded {
    let held = handle.views().last();

    match (stale(&held.views), held.text.is_empty()) {
        (false, _) => held,
        (true, nothing_held) => {
            let (behind, events) = (handle.clone(), events.clone());
            // Spawned, so a client that gives up cannot leave the rebuild unpolled.
            let rebuild = tokio::spawn(async move { behind.refresh(&events).await });
            if !nothing_held {
                return held;
            }
            drop(rebuild.await);
            handle.views().last()
        }
    }
}

/// How far back a window of [`WINDOWS`] counts clicks; none for all of history.
pub(crate) fn window_secs(window: &str) -> Option<i64> {
    match window {
        "1h" => Some(3600),
        "24h" => Some(86_400),
        "7d" => Some(604_800),
        _ => None,
    }
}

/// The window's totals, the dearest rows kept.
fn read_costs(meta: &Path, window: &str) -> Option<CostBreakdown> {
    let since = window_secs(window).map_or(0, |secs| {
        crate::perf_run::now_ms().saturating_sub(secs.saturating_mul(1000))
    });
    let mut found = ob_view::cost::breakdown(
        meta,
        None,
        ob_history::num::to_f64(since),
        Some(crate::providers::PROVIDERS.vocabulary()),
    )?;
    found.rows.truncate(MAX_ROWS);

    Some(found)
}

/// The held totals; only a window with none held waits for a read, and a failed one is tried again.
fn costs_of(meta: &Path, folded: &Folded, window: &'static str) -> Option<CostBreakdown> {
    let kept = || folded.costs.lock().unwrap_or_else(PoisonError::into_inner);
    let held = kept().get(window).cloned();
    if held.is_some() {
        return held;
    }
    let found = read_costs(meta, window)?;
    kept().insert(window, found.clone());

    Some(found)
}

async fn window_reply(handle: &PerfHandle, events: &Events, window: &'static str) -> Option<Reply> {
    let folded = current(handle, events).await;
    let problem = handle.last_error();

    blocking(handle, move |found| {
        let thresholds = perf_thresholds::of(found.root());

        let now = crate::perf_run::now_ms();
        let secs = window_secs(window);
        let since = secs.map_or(0, |secs| now.saturating_sub(secs.saturating_mul(1000)));

        model(&Perf {
            overbridge: Some(PerfOverbridge {
                commands: found.commands(secs),
                ..crate::self_run::overbridge(found.meta(), since, now)
            }),
            cost_totals: costs_of(found.meta(), &folded, window),
            controls: found.controls(window_secs(window)),
            controls_at: Some(crate::perf_run::now_ms()),
            picks: found.picks(window),
            ..perf_of(window, &folded.views, problem, &thresholds)
        })
    })
    .await
}

async fn folded_reply(handle: &PerfHandle, events: &Events) -> Reply {
    let folded = current(handle, events).await;

    if folded.text.is_empty() {
        let why = handle
            .last_error()
            .unwrap_or_else(|| "no perf views yet".to_owned());

        return Reply::json(502, &json!({ "error": why }));
    }

    Reply {
        status: 200,
        body: folded.text.to_string(),
    }
}

async fn stats_reply(handle: &PerfHandle, events: &Events) -> Option<Reply> {
    let folded = current(handle, events).await;

    blocking(handle, move |found| stats_of(found, &folded)).await
}

/// Held locked while it builds, so requests that arrive together build it once. A failure and a reply with no views are not kept.
/// While rebuilds fail no new one comes, so the kept body is built again.
fn stats_of(handle: &PerfHandle, folded: &Folded) -> Reply {
    let mut kept = folded.stats.lock().unwrap_or_else(PoisonError::into_inner);
    if handle.last_error().is_none()
        && let Some(body) = kept.as_ref()
    {
        return Reply {
            status: 200,
            body: body.clone(),
        };
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        });

    let built =
        view_extra::stats(handle.meta(), now, &folded.text).map(|value| Reply::json(200, &value));
    if let Ok(reply) = &built
        && !folded.text.is_empty()
    {
        *kept = Some(reply.body.clone());
    }
    drop(kept);

    built.unwrap_or_else(|why| Reply::json(502, &json!({ "error": why.0 })))
}

/// Whether `rest` (the path past `/view/`) is one of these views.
#[must_use]
pub(crate) fn claims(rest: &str) -> bool {
    rest == STATS || rest.split('/').next() == Some(PERF)
}

pub(crate) fn sample_reply(usage: &UsageStore, rest: &str) -> Option<Reply> {
    match rest {
        PROCS => Some(model(&usage.procs())),
        USAGE => Some(model(&usage.last().as_deref())),
        _ => None,
    }
}

/// `rest` is one [`claims`] took; 404 for a window `perf.json` does not have.
pub(crate) async fn answer(handle: &PerfHandle, events: &Events, rest: &str) -> Option<Reply> {
    if rest == STATS {
        return stats_reply(handle, events).await;
    }
    if rest == PERF {
        return Some(folded_reply(handle, events).await);
    }
    if rest == CHECKS {
        return blocking(handle, |found| model(&checks_view::current(found.meta()))).await;
    }
    let asked = rest.strip_prefix("perf/");

    match WINDOWS.into_iter().find(|window| Some(*window) == asked) {
        Some(window) => window_reply(handle, events, window).await,
        None => Some(Reply::json(
            404,
            &json!({ "error": format!("no view {rest}") }),
        )),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::files::meta_dir;

    fn root() -> (tempfile::TempDir, PerfHandle) {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(meta_dir(dir.path())).expect("meta");
        let handle = PerfHandle::new(dir.path());

        (dir, handle)
    }

    /// A `perf.json` computed now, holding one error in its `all` window.
    fn kept_error(handle: &PerfHandle) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_millis();
        let row = r#"{"component":"server","message":"kept","count":1,"firstAt":1,"lastAt":2,"workspaces":[]}"#;

        handle
            .views()
            .keep(format!(
                r#"{{"at":{now},"windows":{{"all":{{"errors":[{row}]}}}}}}"#
            ))
            .expect("views");
    }

    #[test]
    fn a_rebuild_rereads_the_held_totals_behind_the_reply() {
        let (dir, handle) = root();
        let meta = meta_dir(dir.path());
        kept_error(&handle);
        let held = handle.views().last();
        assert_eq!(costs_of(&meta, &held, "all").expect("totals").rows.len(), 0);

        std::fs::create_dir_all(meta.join("ci-jobs")).expect("ledger dir");
        std::fs::write(
            meta.join("ci-jobs/jobs.jsonl"),
            concat!(
                r#"{"ws":"w","run":1,"workflow":"CI","name":"test","labels":["ubuntu-latest"],"#,
                r#""startedMs":1000,"endedMs":61000,"result":"success"}"#,
                "\n"
            ),
        )
        .expect("ledger");
        kept_error(&handle);
        let rebuilt = handle.views().last();
        assert_eq!(
            costs_of(&meta, &rebuilt, "all").expect("held").rows.len(),
            0
        );

        handle.views().reread_costs(&meta);

        assert_eq!(
            costs_of(&meta, &rebuilt, "all").expect("reread").rows.len(),
            1
        );
    }

    async fn get(handle: &PerfHandle, rest: &str) -> (u16, Value) {
        let got = answer(handle, &Events::default(), rest)
            .await
            .expect("reply");

        (
            got.status,
            serde_json::from_str(&got.body).expect("json body"),
        )
    }

    async fn errors_and_problem(handle: &PerfHandle) -> (Value, Value) {
        let (_, body) = get(handle, "perf/all").await;

        (
            body["errors"][0]["message"].clone(),
            body["problem"].clone(),
        )
    }

    #[tokio::test]
    async fn a_read_that_rebuilds_says_so_on_the_event_stream() {
        let (_dir, handle) = root();
        let events = Events::starting_at(100);
        answer(&handle, &events, "perf/all").await.expect("reply");
        let mut stream = events.subscribe(std::time::Duration::from_secs(60), Some(100));
        let mut frames = Vec::new();

        for _ in 0..4 {
            let frame = stream.next().await.expect("frame");

            frames.push(String::from_utf8_lossy(&frame).into_owned());
        }

        assert_eq!(
            frames[2..],
            [
                "event: changed\nid: 101\ndata: {\"key\":\"perf\",\"seq\":101}\n\n",
                "event: changed\nid: 102\ndata: {\"key\":\"stats\",\"seq\":102}\n\n",
            ]
        );
    }

    #[tokio::test]
    async fn the_four_windows_are_served_and_no_other() {
        let (_dir, handle) = root();
        let mut statuses = Vec::new();

        for rest in [
            "perf/1h", "perf/24h", "perf/7d", "perf/all", "perf/2h", "perf",
        ] {
            statuses.push(get(&handle, rest).await.0);
        }

        assert_eq!(statuses, [200, 200, 200, 200, 404, 200]);
    }

    #[tokio::test]
    async fn a_forced_refresh_shows_on_the_next_read() {
        let (_dir, handle) = root();
        kept_error(&handle);
        let before = errors_and_problem(&handle).await;

        crate::perf_run::answer(&handle, &Events::default(), Some("force=1")).await;
        let after = errors_and_problem(&handle).await;

        assert_eq!(
            (before, after),
            ((json!("kept"), Value::Null), (Value::Null, Value::Null))
        );
    }

    #[tokio::test]
    async fn stale_held_views_are_served_before_their_rebuild_publishes() {
        let (_dir, handle) = root();
        let events = Events::starting_at(100);
        let held = r#"{"at":1,"windows":{}}"#;
        handle.views().keep(held.to_owned()).expect("views");
        let mut stream = events.subscribe(std::time::Duration::from_secs(60), Some(100));

        let first = answer(&handle, &events, "perf").await.expect("reply");
        let mut frames = Vec::new();
        for _ in 0..4 {
            let frame = stream.next().await.expect("frame");
            frames.push(String::from_utf8_lossy(&frame).into_owned());
        }
        let second = answer(&handle, &events, "perf").await.expect("reply");

        assert_eq!(
            (
                first.body.as_str(),
                frames[2].contains(r#""key":"perf""#),
                second.body == held
            ),
            (held, true, false)
        );
    }

    #[tokio::test]
    async fn a_first_read_its_client_gives_up_on_still_publishes() {
        let (_dir, handle) = root();
        let events = Events::starting_at(100);
        let mut stream = events.subscribe(std::time::Duration::from_secs(60), Some(100));

        drop(
            tokio::time::timeout(std::time::Duration::ZERO, answer(&handle, &events, "perf")).await,
        );
        let mut frames = Vec::new();
        for _ in 0..3 {
            let frame = stream.next().await.expect("frame");
            frames.push(String::from_utf8_lossy(&frame).into_owned());
        }

        assert!(frames[2].contains(r#""key":"perf""#), "{frames:?}");
    }

    #[tokio::test]
    async fn a_failed_rebuild_keeps_the_last_views_and_says_why() {
        let (dir, handle) = root();
        handle
            .views()
            .keep(r#"{"at":1,"windows":{}}"#.to_owned())
            .expect("views");
        std::fs::write(meta_dir(dir.path()).join("state.json"), "{").expect("state");

        let events = Events::starting_at(100);
        let mut stream = events.subscribe(std::time::Duration::from_secs(60), Some(100));
        answer(&handle, &events, "perf").await.expect("reply");
        for _ in 0..3 {
            stream.next().await.expect("frame");
        }
        let (status, body) = get(&handle, "perf").await;

        assert_eq!(
            (
                status,
                body,
                errors_and_problem(&handle).await.1.is_string()
            ),
            (200, json!({ "at": 1, "windows": {} }), true)
        );
    }

    #[tokio::test]
    async fn nothing_folded_answers_why_and_writes_no_file() {
        let (dir, handle) = root();
        std::fs::write(meta_dir(dir.path()).join("state.json"), "{").expect("state");
        let failed = get(&handle, "perf").await.0;

        std::fs::remove_file(meta_dir(dir.path()).join("state.json")).expect("state");
        crate::perf_run::answer(&handle, &Events::default(), Some("force=1")).await;

        assert_eq!(
            (
                failed,
                get(&handle, "perf").await.0,
                meta_dir(dir.path()).join("perf.json").exists()
            ),
            (502, 200, false)
        );
    }

    #[tokio::test]
    async fn stats_is_built_once_per_rebuild() {
        let (dir, handle) = root();
        let findings = meta_dir(dir.path()).join("findings");
        let total = async || get(&handle, "stats").await.1["findings"]["total"].clone();
        kept_error(&handle);
        let before = total().await;

        std::fs::create_dir_all(&findings).expect("findings");
        std::fs::write(
            findings.join("w.jsonl"),
            r#"{"kind":"finding","id":"a1","at":5,"ws":"w","source":"copilot","reviewer":"copilot","file":"a.ts","line":1,"severity":"nit","category":"","summary":"s","recommendation":"r"}"#,
        )
        .expect("finding");
        let same_rebuild = total().await;
        kept_error(&handle);
        let rebuilt = total().await;

        std::fs::write(meta_dir(dir.path()).join("state.json"), "{").expect("state");
        crate::perf_run::answer(&handle, &Events::default(), Some("force=1")).await;
        std::fs::remove_file(findings.join("w.jsonl")).expect("finding");

        assert_eq!(
            [before, same_rebuild, rebuilt, total().await],
            [json!(0), json!(0), json!(1), json!(0)]
        );
    }

    #[test]
    fn procs_carry_each_workspace_s_recent_samples() {
        let usage = UsageStore::default();
        let group = |name: &str, kind: &str, cpu: usize| {
            json!({
                "name": name, "kind": kind, "cpuPercent": cpu, "rssKb": 2048,
                "procs": 1, "roots": [], "subagents": [],
            })
        };
        for at in 0..=SERIES {
            usage.keep(
                serde_json::from_value(json!({
                    "at": at, "cpuSeconds": {},
                    "groups": [group("w1", "workspace", at), group("s", "server", at)],
                }))
                .expect("snapshot"),
            );
        }
        let reply = sample_reply(&usage, "procs").expect("claimed");
        let procs: Procs = serde_json::from_str(&reply.body).expect("procs");
        let cpu = |name: &str| {
            let group = procs.groups.iter().find(|group| group.name == name);

            group
                .expect("group")
                .series
                .iter()
                .map(|point| point.cpu_pct.get())
                .collect::<Vec<_>>()
        };

        assert_eq!(
            (
                cpu("w1").len(),
                cpu("w1").first().copied(),
                cpu("w1").last().copied()
            ),
            (60, Some(1.0), Some(60.0))
        );
        assert_eq!(cpu("s"), Vec::<f64>::new());
    }

    #[test]
    fn the_usage_views_show_the_kept_sample() {
        let usage = UsageStore::default();
        let body = |rest| {
            let reply = sample_reply(&usage, rest).expect("claimed");

            serde_json::from_str::<Value>(&reply.body).expect("json body")
        };
        let none = (body("usage"), body("procs"));

        usage.keep(Snapshot {
            at: 7.0,
            groups: Vec::new(),
            cpu_seconds: BTreeMap::new(),
        });

        assert_eq!(
            (
                none,
                body("usage")["at"].as_f64(),
                body("procs")["at"].as_f64()
            ),
            ((Value::Null, json!({ "groups": [] })), Some(7.0), Some(7.0))
        );
    }
}
