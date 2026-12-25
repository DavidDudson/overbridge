use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use ob_analytics::{AnalyticsError, Source, Store};
use serde_json::json;

use crate::files::meta_dir;
use crate::handler::Reply;

pub(crate) const ROUTE: &str = "/analytics";

#[derive(Clone, Debug)]
pub(crate) struct AnalyticsHandle {
    meta: Arc<Path>,
    store: Arc<Mutex<Option<Store>>>,
}

const RECORD_DIRS: [&str; 3] = ["history", "usage-history", "engine-errors"];

fn logs(meta: &Path) -> Vec<(Source, PathBuf)> {
    let mut logs = vec![
        (Source::Jobs, ob_job::path(meta)),
        (Source::Calls, ob_job::calls::path(meta)),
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

    pub(crate) fn tick(&self) {
        let handle = self.clone();
        drop(tokio::task::spawn_blocking(move || handle.ingest()));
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
            json!({"jobs": [{"name": "sweep", "count": 1, "errors": 0, "ms": 5.0}], "calls": []})
        );
    }
}
