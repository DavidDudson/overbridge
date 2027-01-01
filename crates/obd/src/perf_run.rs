//! `POST /refresh/perf[?force=1][&async=1]` answered in obd.
//!
//! One rebuild of `<meta>/perf.json` within a window (`ob_cache` key `perf`: 5 s, a stale set
//! served for 60 s while one builds). The rebuild is `ob_history_native::refresh_perf` on a
//! blocking thread; each rebuild that works, or fails a
//! new way, publishes `perf` and `stats`, whoever asked for it. The reply is `{served, error?}`,
//! or 202 `{queued: "perf"}` under `async=1`, with `error` when the last rebuild failed.

use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use ob_cache::{Cache, CacheError, GetOptions, Got, Options, Served};
use ob_history::recommended::Tally;
use ob_history::store::{Files, Logs};
use ob_perf::WINDOWS;
use ob_proto::gui::perf::{PerfControl, PerfPick, PerfPicks, PerfTimed};
use serde_json::{Map, Value, json};

use crate::analytics_run::AnalyticsHandle;
use crate::events::Events;
use crate::files::meta_dir;
use crate::handler::Reply;
use crate::perf_view::{PerfViews, window_secs};
use crate::top_store::TopStore;

pub(crate) const ROUTE: &str = "/refresh/perf";

const TTL_MS: i64 = 5_000;
const STALE_MS: i64 = 60_000;

struct Inner {
    root: std::path::PathBuf,
    meta: std::path::PathBuf,
    cache: Cache<i64>,
    /// Why the last rebuild failed, so an `async=1` caller hears of it on its next call.
    last_error: Mutex<Option<String>>,
    views: PerfViews,
    analytics: OnceLock<AnalyticsHandle>,
    parts: ob_history_native::Parts,
    tops: OnceLock<TopStore>,
    /// The Recommended picks of each window, folded with the views.
    picks: Mutex<BTreeMap<&'static str, PerfPicks>>,
}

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
    #[must_use]
    pub(crate) fn new(root: &std::path::Path) -> Self {
        Self {
            inner: Arc::new(Inner {
                root: root.to_owned(),
                meta: meta_dir(root),
                cache: Cache::new(Options {
                    max_in_flight: 1,
                    ..Options::default()
                }),
                last_error: Mutex::new(None),
                views: PerfViews::default(),
                analytics: OnceLock::new(),
                parts: ob_history_native::Parts::default(),
                tops: OnceLock::new(),
                picks: Mutex::default(),
            }),
        }
    }

    #[must_use]
    pub(crate) fn reading(self, analytics: AnalyticsHandle) -> Self {
        drop(self.inner.analytics.set(analytics));
        self
    }

    #[must_use]
    pub(crate) fn holding(self, tops: TopStore) -> Self {
        drop(self.inner.tops.set(tops));
        self
    }

    /// None when the last rebuild worked or none ran.
    #[must_use]
    pub(crate) fn last_error(&self) -> Option<String> {
        self.inner
            .last_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn root(&self) -> &std::path::Path {
        &self.inner.root
    }

    pub(crate) fn meta(&self) -> &std::path::Path {
        &self.inner.meta
    }

    /// Every control ever clicked, counting the last `secs` or all time; none when the click store cannot be read.
    pub(crate) fn controls(&self, secs: Option<i64>) -> Option<Vec<PerfControl>> {
        let analytics = self
            .inner
            .analytics
            .get()
            .filter(|found| found.caught_up())?;
        let since = secs.map(|secs| (now_ms() / 1000).saturating_sub(secs));
        let used = analytics
            .reader()
            .ok()?
            .used(since)
            .inspect_err(|err| tracing::warn!("analytics read: {err}"))
            .ok()?;

        Some(
            used.into_iter()
                .map(|row| PerfControl {
                    id: row.id,
                    screen: row.screen,
                    count: row.count,
                    last_ms: row.last_ms,
                })
                .collect(),
        )
    }

    /// The CLI's commands since `secs` ago, or ever; none when the store cannot be read.
    pub(crate) fn commands(&self, secs: Option<i64>) -> Option<Vec<PerfTimed>> {
        let analytics = self
            .inner
            .analytics
            .get()
            .filter(|found| found.caught_up())?;
        let since = secs.map(|secs| now_ms().saturating_div(1000).saturating_sub(secs));

        analytics
            .reader()
            .ok()?
            .call_stats(since)
            .inspect_err(|err| tracing::warn!("analytics read: {err}"))
            .ok()
            .map(crate::self_stats::commands)
    }

    /// How the questions of `window` were answered, as of the last rebuild; none when none was.
    pub(crate) fn picks(&self, window: &str) -> Option<PerfPicks> {
        self.inner
            .picks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(window)
            .cloned()
    }

    pub(crate) fn views(&self) -> &PerfViews {
        &self.inner.views
    }

    /// Rebuild unless one ran within the window, and wait for it; a failure shows in
    /// [`Self::last_error`].
    pub(crate) async fn refresh(&self, events: &Events) {
        let got = self.get(events, GetOptions::new(TTL_MS, STALE_MS)).await;

        drop(got.inspect_err(log_rebuild));
    }

    async fn get(&self, events: &Events, opts: GetOptions) -> Result<Got<i64>, CacheError> {
        let inner = Arc::clone(&self.inner);
        let events = events.clone();
        let fetch = move || -> Pin<Box<dyn Future<Output = Result<i64, String>> + Send>> {
            Box::pin(inner.rebuild(events))
        };

        self.inner.cache.get("perf", fetch, opts).await
    }
}

fn pick(skill: &str, tally: Tally) -> PerfPick {
    let count = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);

    PerfPick {
        skill: skill.to_owned(),
        recommended: count(tally.recommended),
        noted: count(tally.noted),
        other: count(tally.other),
        custom: count(tally.custom),
        unmarked: count(tally.unmarked),
        multi: count(tally.multi),
        rate: tally.rate().map(count),
    }
}

fn log_rebuild(err: &CacheError) {
    tracing::debug!(error = %err.0, "perf views not rebuilt");
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

impl Inner {
    /// Fold the history into new views and hold them.
    fn fold(&self) -> Result<(), String> {
        let analytics = self.analytics.get().filter(|found| found.caught_up());
        let tops = |ws: &str| {
            let held = self.tops.get()?.get(ws)?;

            Some(Value::clone(&held))
        };
        let text = analytics
            .map_or_else(
                || {
                    ob_history_native::fold_perf(
                        &self.meta,
                        &tops,
                        crate::providers::PROVIDERS.vocabulary(),
                    )
                },
                |logs| {
                    ob_history_native::fold_perf_held(
                        &self.meta,
                        logs,
                        &self.parts,
                        &tops,
                        crate::providers::PROVIDERS.vocabulary(),
                    )
                },
            )
            .map_err(|why| why.0)?;

        self.fold_picks();
        self.views.keep(text)?;
        self.views.reread_costs(&self.meta);

        Ok(())
    }

    fn fold_picks(&self) {
        let now = now_ms();
        let sinces = WINDOWS.map(|window| {
            let since =
                window_secs(window).map_or(0, |secs| now.saturating_sub(secs.saturating_mul(1000)));

            ob_history::num::to_f64(since)
        });
        let files = Files(&self.meta);
        let logs: &dyn Logs = match self.analytics.get().filter(|found| found.caught_up()) {
            Some(analytics) => analytics,
            None => &files,
        };
        let held = WINDOWS
            .into_iter()
            .zip(ob_history::recommended::windows(&self.meta, logs, sinces))
            .filter(|(_, report)| !report.skills.is_empty())
            .map(|(window, report)| {
                let picks = PerfPicks {
                    total: pick("All skills", report.total),
                    skills: report
                        .skills
                        .into_iter()
                        .map(|(skill, tally)| pick(&skill, tally))
                        .collect(),
                };

                (window, picks)
            })
            .collect();

        *self.picks.lock().unwrap_or_else(PoisonError::into_inner) = held;
    }

    async fn rebuild(self: Arc<Self>, events: Events) -> Result<i64, String> {
        let inner = Arc::clone(&self);
        let built = crate::meter::blocking("rebuild", "perf".to_owned(), move || inner.fold())
            .await
            .map_err(|err| err.to_string())?;

        let failed = built.as_ref().err().cloned();
        if let Some(error) = &failed {
            tracing::warn!(error, "could not rebuild the perf views");
        }
        let before = std::mem::replace(
            &mut *self
                .last_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            failed.clone(),
        );
        // A repeated failure publishes nothing, or each re-read would start another.
        if failed.is_none() || failed != before {
            events.publish("perf");
            events.publish("stats");
        }

        built.map(|()| now_ms())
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

/// Answer one `POST /refresh/perf`; 502 `{error}` when the rebuild failed and there is nothing to
/// serve.
pub(crate) async fn answer(handle: &PerfHandle, events: &Events, query: Option<&str>) -> Reply {
    let opts = GetOptions::new(TTL_MS, STALE_MS).swr();
    let opts = if flag(query, "force") {
        opts.force()
    } else {
        opts
    };

    match handle.get(events, opts).await {
        Ok(got) => {
            if let Some(refresh) = got.refresh {
                drop(tokio::spawn(refresh));
            }
            let mut out = Map::new();

            out.insert("served".to_owned(), Value::from(served_name(got.served)));
            if let Some(text) = got.error {
                out.insert("error".to_owned(), Value::from(text));
            }

            Reply::json(200, &Value::Object(out))
        }
        Err(err) => Reply::json(502, &json!({ "error": err.0 })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn served(got: &Reply) -> (u16, Value) {
        (
            got.status,
            serde_json::from_str(&got.body).unwrap_or_default(),
        )
    }

    #[tokio::test]
    async fn a_failed_rebuild_answers_and_keeps_why() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(meta_dir(dir.path())).expect("meta");
        std::fs::write(meta_dir(dir.path()).join("state.json"), "{").expect("state");
        let why = "cannot read state.json: EOF while parsing an object at line 1 column 1";
        let handle = PerfHandle::new(dir.path());
        let got = served(&answer(&handle, &Events::default(), None).await);

        assert_eq!(
            (got, handle.last_error()),
            ((502, json!({ "error": why })), Some(why.to_owned()))
        );
    }

    #[tokio::test]
    async fn a_rebuild_runs_once_per_window() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = PerfHandle::new(dir.path());
        let events = Events::default();
        let first = served(&answer(&handle, &events, None).await);
        let again = served(&answer(&handle, &events, None).await);

        assert_eq!(
            (first, again),
            (
                (200, json!({ "served": "fresh" })),
                (200, json!({ "served": "hit" }))
            )
        );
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
