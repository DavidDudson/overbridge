//! `POST /refresh/perf[?force=1][&async=1]` answered in obd (port of `perfRoute` in `src/server.ts` and `src/server-perf-worker.ts`).
//!
//! One rebuild of `<meta>/perf.json` within a window (`ob_cache` key `perf`: 5 s, a stale set served for 60 s while one builds). The rebuild is
//! `ob_history_native::refresh_perf` on a blocking thread; `perf` and `stats` are published once it has. The reply is `{served, error?}`, 202
//! `{queued: "perf"}` under `async=1`. A rebuild that port cannot do exactly as TypeScript does (the links of a claimed workspace) is a
//! failure the TS server answers: `answer` returns none when it fails with nothing to serve.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ob_cache::{Cache, GetOptions, Options, Served};
use serde_json::{Map, Value, json};

use crate::events::Events;
use crate::files::meta_dir;
use crate::handler::Reply;

/// The path of the route.
pub(crate) const ROUTE: &str = "/refresh/perf";

const TTL_MS: i64 = 5_000;
const STALE_MS: i64 = 60_000;

struct Inner {
    meta: std::path::PathBuf,
    cache: Cache<i64>,
    declined: AtomicBool,
}

/// The perf refresher.
#[derive(Clone)]
pub(crate) struct PerfHandle {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for PerfHandle {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("PerfHandle").finish_non_exhaustive()
    }
}

impl PerfHandle {
    /// A refresher of the perf views under `root`.
    #[must_use]
    pub(crate) fn new(root: &std::path::Path) -> Self {
        Self {
            inner: Arc::new(Inner {
                meta: meta_dir(root),
                cache: Cache::new(Options {
                    max_in_flight: 1,
                    ..Options::default()
                }),
                declined: AtomicBool::new(false),
            }),
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

impl Inner {
    async fn rebuild(self: Arc<Self>) -> Result<i64, String> {
        let meta = self.meta.clone();
        let built = tokio::task::spawn_blocking(move || ob_history_native::refresh_perf(&meta))
            .await
            .map_err(|err| err.to_string())?;

        self.declined.store(built.is_err(), Ordering::SeqCst);

        built.map(|()| now_ms()).map_err(|why| why.0)
    }
}

const fn served_name(served: Served) -> &'static str {
    match served {
        Served::Hit => "hit",
        Served::Stale => "stale",
        Served::Fresh => "fresh",
        Served::Shared => "shared",
    }
}

/// `?force=1`, `?async=1`.
fn flag(query: Option<&str>, key: &str) -> bool {
    query.is_some_and(|text| {
        text.split('&')
            .find_map(|part| part.strip_prefix(key)?.strip_prefix('='))
            .is_some_and(|value| value == "1")
    })
}

/// `?async=1`: answer at once and let the rebuild run.
#[must_use]
pub(crate) fn is_async(query: Option<&str>) -> bool {
    flag(query, "async")
}

/// Answer one `POST /refresh/perf`; none when the TS server must.
pub(crate) async fn answer(
    handle: &PerfHandle,
    events: &Events,
    query: Option<&str>,
) -> Option<Reply> {
    let inner = Arc::clone(&handle.inner);
    let fetch = move || -> Pin<Box<dyn Future<Output = Result<i64, String>> + Send>> {
        Box::pin(inner.rebuild())
    };
    let opts = GetOptions::new(TTL_MS, STALE_MS).swr();
    let opts = if flag(query, "force") {
        opts.force()
    } else {
        opts
    };

    match handle.inner.cache.get("perf", fetch, opts).await {
        Ok(got) => {
            if got.served == Served::Fresh {
                events.publish("perf");
                events.publish("stats");
            }
            let mut out = Map::new();

            out.insert("served".to_owned(), Value::from(served_name(got.served)));
            if let Some(text) = got.error {
                out.insert("error".to_owned(), Value::from(text));
            }

            Some(Reply::json(200, &Value::Object(out)))
        }
        Err(_) if handle.inner.declined.load(Ordering::SeqCst) => None,
        Err(err) => Some(Reply::json(502, &json!({ "error": err.0 }))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn served(reply: Option<Reply>) -> (u16, Value) {
        reply.map_or((0, Value::Null), |got| {
            (
                got.status,
                serde_json::from_str(&got.body).unwrap_or_default(),
            )
        })
    }

    #[tokio::test]
    async fn a_rebuild_writes_perf_json_once_per_window() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = PerfHandle::new(dir.path());
        let events = Events::default();
        let first = served(answer(&handle, &events, None).await);
        let again = served(answer(&handle, &events, None).await);

        assert_eq!(
            (first, again),
            (
                (200, json!({ "served": "fresh" })),
                (200, json!({ "served": "hit" }))
            )
        );
        assert!(meta_dir(dir.path()).join("perf.json").exists());
    }

    #[test]
    fn async_is_read_from_the_query() {
        assert_eq!(
            [
                is_async(Some("async=1")),
                is_async(Some("force=1")),
                is_async(None)
            ],
            [true, false, false]
        );
    }
}
