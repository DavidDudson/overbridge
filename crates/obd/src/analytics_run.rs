use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use ob_analytics::{AnalyticsError, Resume, Source, Store};
use ob_cache::Cache;
use ob_history::store::{Logs, Stamp};
use serde_json::json;

use crate::files::meta_dir;
use crate::handler::Reply;

pub(crate) const ROUTE: &str = "/analytics";

#[derive(Clone, Debug)]
pub(crate) struct AnalyticsHandle {
    meta: Arc<Path>,
    store: Arc<Mutex<Option<Store>>>,
    reads: Cache<Reply>,
}

const RECORD_DIRS: [&str; 6] = [
    "history",
    "usage-history",
    "engine-errors",
    "job-history",
    "hook-timing",
    "lsp-rules",
];

fn logs(meta: &Path) -> Vec<(Source, PathBuf)> {
    let mut logs = vec![
        (Source::Jobs, ob_job::path(meta)),
        (Source::Calls, ob_job::calls::path(meta)),
        (Source::Clicks, ob_job::clicks::path(meta)),
    ];
    for dir in RECORD_DIRS {
        let folder = meta.join(dir);
        for ws in ob_history::store::workspaces(&folder) {
            let log = ob_history::store::file_for(&folder, &ws);
            logs.push((Source::Lines { dir, ws }, log));
        }
    }
    logs
}

impl Logs for AnalyticsHandle {
    fn workspaces(&self, dir: &str) -> Vec<String> {
        self.read_store(|store| store.workspaces(dir))
    }

    fn lines(&self, dir: &str, ws: &str) -> Vec<u8> {
        self.read_store(|store| store.lines(dir, ws))
    }

    fn stamp(&self, dir: &str, ws: &str) -> Option<Stamp> {
        self.read_store(|store| {
            store
                .stamp(dir, ws)
                .map(|(last, rows)| Some(Stamp { last, rows }))
        })
    }
}

fn catch_up<'a>(meta: &Path, slot: &'a mut Option<Store>) -> Result<&'a Store, AnalyticsError> {
    let store = match slot.take() {
        Some(store) => store,
        None => Store::open(&ob_analytics::path(meta))?,
    };
    let store = slot.insert(store);
    for (source, log) in logs(meta) {
        store.ingest(&source, &log)?;
    }
    if let Err(err) = store.upkeep(&ob_analytics::backup_path(meta), SystemTime::now()) {
        tracing::warn!("analytics upkeep: {err}");
    }
    Ok(store)
}

impl AnalyticsHandle {
    #[must_use]
    pub(crate) fn new(root: &Path) -> Self {
        Self {
            meta: Arc::from(meta_dir(root)),
            store: Arc::default(),
            reads: crate::history_run::shared_reads(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<Store>> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ingest(&self) {
        let Ok(mut slot) = self.store.try_lock() else {
            return;
        };
        if !logs(&self.meta).iter().any(|(_, log)| log.exists()) {
            return;
        }
        if let Err(err) = catch_up(&self.meta, &mut slot) {
            tracing::warn!("analytics: {err}");
        }
    }

    fn read_store<T: Default>(&self, query: impl FnOnce(&Store) -> Result<T, AnalyticsError>) -> T {
        let found = self.lock().as_ref().map(query);
        found.map_or_else(T::default, |read| {
            read.unwrap_or_else(|err| {
                tracing::warn!("analytics read: {err}");
                T::default()
            })
        })
    }

    pub(crate) fn meta(&self) -> &Path {
        &self.meta
    }

    pub(crate) const fn reads(&self) -> &Cache<Reply> {
        &self.reads
    }

    /// A connection of the caller's own, so its reads wait on neither an ingest nor each other.
    pub(crate) fn reader(&self) -> Result<Store, AnalyticsError> {
        Store::reader(&ob_analytics::path(&self.meta))
            .inspect_err(|err| tracing::warn!("analytics read: {err}"))
    }

    pub(crate) fn try_lines_to_resume(
        &self,
        log: &Source,
        since_ts: i64,
    ) -> Option<(Vec<u8>, Resume)> {
        self.lock()
            .as_ref()?
            .lines_to_resume(log, since_ts)
            .inspect_err(|err| tracing::warn!("analytics read: {err}"))
            .ok()?
    }

    pub(crate) fn caught_up(&self) -> bool {
        catch_up(&self.meta, &mut self.lock())
            .inspect_err(|err| tracing::warn!("analytics: {err}"))
            .is_ok()
    }

    pub(crate) fn tick(&self) {
        let handle = self.clone();
        drop(tokio::task::spawn_blocking(move || {
            crate::meter::tally("analytics-ingest", || handle.ingest());
        }));
    }

    fn summary(&self) -> Reply {
        let mut slot = self.lock();
        match catch_up(&self.meta, &mut slot).and_then(Store::summary) {
            Ok(summary) => Reply::json(200, &json!(summary)),
            Err(err) => Reply::json(502, &json!({ "error": err.to_string() })),
        }
    }

    pub(crate) async fn read(&self) -> Reply {
        let handle = self.clone();
        tokio::task::spawn_blocking(move || handle.summary())
            .await
            .unwrap_or_else(|err| Reply::json(502, &json!({ "error": err.to_string() })))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    use super::*;

    #[tokio::test]
    async fn the_route_answers_with_every_row_logged_before_it() {
        let root = tempfile::tempdir().unwrap();
        let meta = meta_dir(root.path());
        let record = ob_job::record("sweep", 5, true, 1000, ob_meter::JobUse::default());
        ob_job::append(&meta, record, ob_job::JOB_HISTORY_MAX_BYTES).unwrap();

        let reply = AnalyticsHandle::new(root.path()).read().await;

        let body: Value = serde_json::from_str(&reply.body).unwrap();
        assert_eq!(
            body,
            json!({"jobs": [{"name": "sweep", "count": 1, "errors": 0, "ms": 5.0}], "calls": [], "clicks": []})
        );
    }

    #[test]
    fn history_lines_outlive_the_log_they_were_read_from() {
        let root = tempfile::tempdir().unwrap();
        let folder = meta_dir(root.path()).join("history");
        std::fs::create_dir_all(&folder).unwrap();
        let log = folder.join("a.jsonl");
        std::fs::write(&log, "{\"kind\":\"hook\",\"at\":1000}\n").unwrap();
        let handle = AnalyticsHandle::new(root.path());
        assert!(handle.caught_up());

        std::fs::write(&log, "{\"kind\":\"hook\",\"at\":2000}\n").unwrap();
        assert!(handle.caught_up());

        assert_eq!(handle.workspaces("history"), ["a"]);
        assert_eq!(
            String::from_utf8(handle.lines("history", "a")).unwrap(),
            "{\"kind\":\"hook\",\"at\":1000}\n{\"kind\":\"hook\",\"at\":2000}\n"
        );
    }
}
