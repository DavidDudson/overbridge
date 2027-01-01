use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use ob_analytics::{AnalyticsError, Store};
use ob_cache::{Cache, GetOptions, Options};
use ob_history::store::{Files, Logs, safe_name};
use ob_history_native::{Asked, serve_logs};
use serde_json::{Value, json};

use crate::analytics_run::AnalyticsHandle;
use crate::handler::Reply;
use crate::top_store::TopStore;

pub use ob_daemon_proto::wire::HISTORY_ROUTE as ROUTE;
pub(crate) const BODY_MAX: usize = 64 * 1024;

/// Different requests read at once; each may hold its whole window in memory.
const IN_FLIGHT: usize = 2;

/// Distinct requests waiting for a turn; one more is refused, so its caller reads the files.
const QUEUED: usize = 4;

/// Identical requests share one read, and no answer is served again once it is out.
pub(crate) fn shared_reads() -> Cache<Reply> {
    Cache::new(Options {
        max_in_flight: IN_FLIGHT,
        backoff_base_ms: 0,
        ..Options::default()
    })
}

#[derive(Debug)]
struct Snapshot<'a> {
    analytics: &'a AnalyticsHandle,
    /// Connections no query holds; each thread of a fold reads on its own.
    idle: Mutex<Vec<Store>>,
    failed: AtomicBool,
}

impl Snapshot<'_> {
    fn read(&self, query: impl FnOnce(&Store) -> Result<Vec<u8>, AnalyticsError>) -> Vec<u8> {
        let held = self.idle().pop();
        let got = held
            .map_or_else(|| self.analytics.reader(), Ok)
            .and_then(|reader| {
                let lines = query(&reader)?;
                self.idle().push(reader);
                Ok(lines)
            });

        got.unwrap_or_else(|err| {
            tracing::warn!("analytics read: {err}");
            self.failed.store(true, Ordering::Relaxed);
            Vec::new()
        })
    }

    fn idle(&self) -> MutexGuard<'_, Vec<Store>> {
        self.idle.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Logs for Snapshot<'_> {
    fn workspaces(&self, dir: &str) -> Vec<String> {
        Files(self.analytics.meta()).workspaces(dir)
    }

    fn lines(&self, dir: &str, ws: &str) -> Vec<u8> {
        self.lines_since(dir, ws, 0)
    }

    fn lines_since(&self, dir: &str, ws: &str, since_ms: i64) -> Vec<u8> {
        self.read(|reader| reader.window(dir, &safe_name(ws), since_ms))
    }

    fn lines_from(&self, dir: &str, ws: &str, since_ms: i64) -> Vec<u8> {
        self.read(|reader| reader.lines_since(dir, &safe_name(ws), since_ms.div_euclid(1000)))
    }

    fn skill_starts(&self, dir: &str, ws: &str) -> Vec<u8> {
        self.read(|reader| reader.skill_starts(dir, &safe_name(ws)))
    }
}

fn unavailable(why: &str) -> Reply {
    Reply::json(502, &json!({ "error": why }))
}

/// The answer to `body`, read once however many ask for it at the same time.
pub(crate) async fn shared(analytics: AnalyticsHandle, body: Vec<u8>, tops: TopStore) -> Reply {
    let key = String::from_utf8_lossy(&body).into_owned();
    let reads = analytics.reads().clone();
    let stats = reads.stats();

    if stats.queued >= QUEUED && !stats.key(&key).is_some_and(|held| held.in_flight) {
        return Reply::json(503, &json!({ "error": "history is busy" }));
    }

    let read = move || {
        tokio::task::spawn_blocking(move || {
            crate::meter::measure("view", "history", || answer(&analytics, &body, &tops))
        })
    };
    let got = reads.get(&key, read, GetOptions::new(0, 0)).await;
    reads.forget(&key);

    match got {
        Ok(got) if got.error.is_none() => got.value,
        _ => Reply::json(500, &json!({ "error": "history call aborted" })),
    }
}

fn answer(analytics: &AnalyticsHandle, body: &[u8], tops: &TopStore) -> Reply {
    let Ok(asked) = serde_json::from_slice::<Asked>(body) else {
        return Reply::json(400, &json!({ "error": "body must be a history request" }));
    };
    if !analytics.caught_up() {
        return unavailable("analytics is behind");
    }
    let Ok(reader) = analytics.reader() else {
        return unavailable("analytics cannot be read");
    };
    let snapshot = Snapshot {
        analytics,
        idle: Mutex::new(vec![reader]),
        failed: AtomicBool::new(false),
    };
    let served = serve_logs(
        &asked.argv,
        (analytics.meta(), crate::providers::PROVIDERS.vocabulary()),
        &snapshot,
        asked.tz.as_deref(),
        &|ws| tops.get(ws).map(|held| Value::clone(&held)),
    );
    if snapshot.failed.load(Ordering::Relaxed) {
        return unavailable("analytics cannot be read");
    }

    Reply::json(200, &json!(served))
}

#[cfg(test)]
mod tests {
    use ob_history_native::Served;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::files::meta_dir;

    const BODY: &[u8] = br#"{"argv":["history","--by","jobs","--json"],"tz":null}"#;

    fn root_with_a_job() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let folder = meta_dir(root.path()).join("job-history");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("server.jsonl"),
            "{\"kind\":\"job\",\"at\":1000,\"job\":\"sweep\",\"ms\":5,\"outcome\":\"ok\"}\n",
        )
        .unwrap();
        root
    }

    #[test]
    fn answers_from_the_database_what_the_files_answer() {
        let root = root_with_a_job();
        let meta = meta_dir(root.path());
        let asked: Asked = serde_json::from_slice(BODY).unwrap();
        let from_files = ob_history_native::serve_cli(
            &asked.argv,
            &meta,
            &|_| None,
            crate::providers::PROVIDERS.vocabulary(),
        );
        let handle = AnalyticsHandle::new(root.path());
        assert_eq!(answer(&handle, BODY, &TopStore::default()).status, 200);
        std::fs::write(meta.join("job-history/server.jsonl"), "").unwrap();

        let reply = answer(&handle, BODY, &TopStore::default());

        assert_eq!(
            serde_json::from_str::<Served>(&reply.body).unwrap(),
            from_files
        );
        assert!(from_files.out.contains("sweep"), "{from_files:?}");
    }

    #[tokio::test]
    async fn identical_requests_in_flight_read_once() {
        let root = root_with_a_job();
        let handle = AnalyticsHandle::new(root.path());
        let ask = || shared(handle.clone(), BODY.to_vec(), TopStore::default());

        let (first, second, third) = tokio::join!(ask(), ask(), ask());

        assert_eq!([first.status, second.status, third.status], [200; 3]);
        assert_eq!(handle.reads().stats().fetches, 1);
        assert_eq!(handle.reads().stats().keys.len(), 0);
    }

    #[tokio::test]
    async fn a_request_past_the_queue_is_refused() {
        let root = root_with_a_job();
        let handle = AnalyticsHandle::new(root.path());
        let ask = |hours: u8| {
            let body = format!(r#"{{"argv":["history","--hours","{hours}"],"tz":null}}"#);
            shared(handle.clone(), body.into_bytes(), TopStore::default())
        };

        let replies = tokio::join!(ask(1), ask(2), ask(3), ask(4), ask(5), ask(6), ask(7));

        assert_eq!(
            (replies.0.status, replies.5.status, replies.6.status),
            (200, 200, 503)
        );
    }

    #[test]
    fn a_windowed_view_from_the_database_matches_the_files() {
        let root = tempfile::tempdir().unwrap();
        let meta = meta_dir(root.path());
        let folder = meta.join("history");
        std::fs::create_dir_all(&folder).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let (old, stage, fresh) = (now - 90 * 3_600_000, now - 80 * 3_600_000, now - 60_000);
        std::fs::write(
            folder.join("a.jsonl"),
            format!(
                r#"{{"kind":"claude","at":{old},"event":"UserPromptSubmit"}}
{{"kind":"claude","at":{old},"event":"Stop"}}
{{"kind":"stage","at":{stage},"stage":"implement"}}
{{"kind":"claude","at":{fresh},"event":"UserPromptSubmit"}}
{{"kind":"claude","at":{fresh},"event":"PreToolUse","tool":"Bash","id":"2"}}
{{"kind":"claude","at":{fresh},"event":"PostToolUse","tool":"Bash","id":"2"}}
{{"kind":"claude","at":{fresh},"event":"Stop"}}
"#
            ),
        )
        .unwrap();
        let body = br#"{"argv":["history","--hours","24","--json"],"tz":null}"#;
        let asked: Asked = serde_json::from_slice(body).unwrap();

        let reply = answer(
            &AnalyticsHandle::new(root.path()),
            body,
            &TopStore::default(),
        );

        let served: Served = serde_json::from_str(&reply.body).unwrap();
        assert!(served.out.contains(r#""stage": "implement""#), "{served:?}");
        let from_files = ob_history_native::serve_cli(
            &asked.argv,
            &meta,
            &|_| None,
            crate::providers::PROVIDERS.vocabulary(),
        );
        assert!(served.out.contains(r#""awayMs": 323940000"#), "{served:?}");
        // a stage still open is timed to each call's own clock
        let without_clock = |out: &str| {
            out.lines()
                .filter(|line| !line.contains("wallMs") && !line.contains("externalWaitMs"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(without_clock(&served.out), without_clock(&from_files.out));
    }

    #[test]
    fn the_lsp_view_reaches_two_weeks_back_in_the_database() {
        let root = tempfile::tempdir().unwrap();
        let meta = meta_dir(root.path());
        let folder = meta.join("history");
        std::fs::create_dir_all(&folder).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let (oldest, last_week, fresh) =
            (now - 500 * 3_600_000, now - 240 * 3_600_000, now - 60_000);
        std::fs::write(
            folder.join("a.jsonl"),
            format!(
                r#"{{"kind":"claude","at":{oldest},"event":"PreToolUse","tool":"Read"}}
{{"kind":"claude","at":{last_week},"event":"PostToolUse","tool":"Read","out":50000}}
{{"kind":"claude","at":{fresh},"event":"PostToolUse","tool":"Read","out":13000}}
"#
            ),
        )
        .unwrap();
        let body = br#"{"argv":["history","--by","lsp","--hours","24","--json"],"tz":null}"#;
        let asked: Asked = serde_json::from_slice(body).unwrap();

        let reply = answer(
            &AnalyticsHandle::new(root.path()),
            body,
            &TopStore::default(),
        );

        let served: Served = serde_json::from_str(&reply.body).unwrap();
        let from_files = ob_history_native::serve_cli(
            &asked.argv,
            &meta,
            &|_| None,
            crate::providers::PROVIDERS.vocabulary(),
        );
        assert!(from_files.out.contains("50000"), "{from_files:?}");
        assert_eq!(served.out, from_files.out);
    }

    #[test]
    fn an_ask_names_a_skill_started_long_before_the_window() {
        let root = tempfile::tempdir().unwrap();
        let meta = meta_dir(root.path());
        for folder in ["history", "asks"] {
            std::fs::create_dir_all(meta.join(folder)).unwrap();
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let (oldest, old, fresh) = (now - 100 * 3_600_000, now - 90 * 3_600_000, now - 60_000);
        std::fs::write(
            meta.join("history/a.jsonl"),
            format!(
                r#"{{"kind":"claude","at":{oldest},"event":"PreToolUse","tool":"Read"}}
{{"kind":"claude","at":{old},"event":"PreToolUse","tool":"Skill","label":"overbridge:ship-pr"}}
"#
            ),
        )
        .unwrap();
        std::fs::write(
            meta.join("asks/a.jsonl"),
            format!(r#"{{"event":"asked","id":"q","at":{fresh},"questions":[]}}"#),
        )
        .unwrap();
        let body = br#"{"argv":["history","--by","asks","--hours","24","--json"],"tz":null}"#;
        let asked: Asked = serde_json::from_slice(body).unwrap();

        let reply = answer(
            &AnalyticsHandle::new(root.path()),
            body,
            &TopStore::default(),
        );

        let served: Served = serde_json::from_str(&reply.body).unwrap();
        let from_files = ob_history_native::serve_cli(
            &asked.argv,
            &meta,
            &|_| None,
            crate::providers::PROVIDERS.vocabulary(),
        );
        assert!(served.out.contains("ship-pr"), "{served:?}");
        assert_eq!(served.out, from_files.out);
    }

    #[test]
    fn a_database_that_cannot_open_is_not_answered() {
        let root = root_with_a_job();
        std::fs::create_dir_all(ob_analytics::path(&meta_dir(root.path()))).unwrap();

        let reply = answer(
            &AnalyticsHandle::new(root.path()),
            BODY,
            &TopStore::default(),
        );

        assert_eq!(reply.status, 502);
    }
}
