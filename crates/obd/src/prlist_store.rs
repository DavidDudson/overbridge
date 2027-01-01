use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ob_forge::{PrListCache, PrListKind};
use ob_prlist::Lists;
use serde_json::{Value, json};

use crate::events::Events;
use crate::handler::Reply;

const STATE_FILE: &str = "prlist-state.json";

const VIEW_PREFIX: &str = "/view/prlist/";

pub(crate) const BODY_MAX: usize = 4 * 1024 * 1024;

#[must_use]
pub(crate) fn view_kind(path: &str) -> Option<PrListKind> {
    PrListKind::parse(path.strip_prefix(VIEW_PREFIX)?)
}

#[must_use]
pub(crate) fn result_kind(path: &str) -> Option<PrListKind> {
    PrListKind::parse(
        path.strip_prefix(crate::prlist_run::ROUTE_PREFIX)?
            .strip_suffix("/result")?,
    )
}

fn former(meta: &Path) -> BTreeMap<String, PrListCache> {
    [PrListKind::Prs, PrListKind::Reviews]
        .into_iter()
        .filter_map(|kind| {
            let name = kind.name();
            let text = std::fs::read_to_string(meta.join(format!("prlist-{name}.json"))).ok()?;

            Some((name.to_owned(), serde_json::from_str(&text).ok()?))
        })
        .collect()
}

#[derive(Debug, Default)]
struct Held {
    file: Option<PathBuf>,
    lists: BTreeMap<String, PrListCache>,
}

impl Held {
    fn set(&mut self, kind: PrListKind, cache: PrListCache) {
        let old = self.lists.insert(kind.name().to_owned(), cache);
        let Some(file) = &self.file else {
            return;
        };
        // a list never read in full has nothing to compare with, so it records nothing
        if let (Some(old), Some(new), Some(meta)) = (
            old.filter(|old| old.full_at.is_some()),
            self.lists.get(kind.name()),
            file.parent(),
        ) {
            crate::milestone_log::record(meta, kind, &old.rows, &new.rows);
        }
        if let Err(err) = ob_fs::write_json(file, &self.lists) {
            tracing::warn!("prlist: could not store the restart state: {err}");
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct PrListStore(Arc<Mutex<Held>>);

impl PrListStore {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn open(&self, meta: &Path) {
        let file = meta.join(STATE_FILE);
        let lists = std::fs::read_to_string(&file).map_or_else(
            |_| former(meta),
            |text| serde_json::from_str(&text).unwrap_or_default(),
        );
        let mut held = self.held();

        held.lists = lists;
        held.file = Some(file);
    }

    #[must_use]
    pub fn get(&self, kind: PrListKind) -> Option<PrListCache> {
        self.held().lists.get(kind.name()).cloned()
    }

    pub fn put(&self, kind: PrListKind, cache: PrListCache) {
        self.held().set(kind, cache);
    }

    #[must_use]
    pub fn offer(&self, kind: PrListKind, cache: PrListCache) -> bool {
        let mut held = self.held();

        if held
            .lists
            .get(kind.name())
            .is_some_and(|old| old.at > cache.at)
        {
            return false;
        }
        held.set(kind, cache);

        true
    }

    #[must_use]
    pub(crate) fn rows(&self, kind: PrListKind) -> Vec<Value> {
        self.get(kind).map_or_default(|cache| cache.rows)
    }

    fn value(&self, kind: PrListKind) -> Option<Arc<Value>> {
        serde_json::to_value(self.get(kind)?).ok().map(Arc::new)
    }

    #[must_use]
    pub(crate) fn lists(&self) -> Lists {
        Lists {
            prs: self.value(PrListKind::Prs),
            reviews: self.value(PrListKind::Reviews),
        }
    }

    pub(crate) fn view_reply(&self, kind: PrListKind) -> Reply {
        self.value(kind).map_or_else(
            || Reply::json(404, &json!({ "error": "no PR list yet" })),
            |cache| Reply::json(200, &cache),
        )
    }

    pub(crate) fn result(&self, kind: PrListKind, body: &[u8], events: &Events) -> Reply {
        let Ok(cache) = serde_json::from_slice::<PrListCache>(body) else {
            return Reply::json(400, &json!({ "error": "bad body" }));
        };
        let (at, rows) = (cache.at, cache.rows.len());

        if self.offer(kind, cache) {
            publish(events, kind);
        }

        Reply::json(200, &json!({ "served": at, "rows": rows }))
    }
}

pub(crate) fn publish(events: &Events, kind: PrListKind) {
    events.publish(&format!("prlist:{}", kind.name()));
    events.publish(&format!("prs:{}", kind.name()));
    events.publish("work-index");
    if kind == PrListKind::Prs {
        events.publish("sidebar");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache(at: u64) -> PrListCache {
        PrListCache {
            at,
            rows: vec![json!({"number": at})],
            ..PrListCache::default()
        }
    }

    #[test]
    fn a_list_survives_a_restart() {
        let meta = tempfile::tempdir().unwrap();
        let before = PrListStore::default();
        before.open(meta.path());
        before.put(PrListKind::Reviews, cache(7));

        let after = PrListStore::default();
        after.open(meta.path());

        assert_eq!(
            (after.get(PrListKind::Reviews), after.get(PrListKind::Prs)),
            (Some(cache(7)), None)
        );
    }

    #[test]
    fn a_change_between_two_reads_is_logged_across_a_restart() {
        let root = tempfile::tempdir().unwrap();
        let meta = root.path().join(".overbridge");
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(
            meta.join("state.json"),
            json!({"version": 1, "workspaces": {"w1": {"repos": {"app": {"branch": "feat/a"}}}}})
                .to_string(),
        )
        .unwrap();
        let row = |merged: bool| json!({"repo": "o/app", "number": 7, "title": "t", "url": "u", "branch": "feat/a", "merged": merged});
        std::fs::write(
            root.path().join("repos.toml"),
            "[repos.app]\nurl = \"git@github.com:o/app.git\"\n",
        )
        .unwrap();
        let list = |at: u64, merged: bool| PrListCache {
            at,
            full_at: Some(at),
            rows: vec![row(merged)],
            ..PrListCache::default()
        };
        let before = PrListStore::default();
        before.open(&meta);
        before.put(PrListKind::Prs, list(1, false));

        let after = PrListStore::default();
        after.open(&meta);
        after.put(PrListKind::Prs, list(2, true));

        let log: Value =
            serde_json::from_str(&std::fs::read_to_string(meta.join("milestones.json")).unwrap())
                .unwrap();
        let entry = &log["entries"][0];
        assert_eq!(
            (
                &entry["kind"],
                &entry["ws"],
                log["entries"].as_array().map(Vec::len)
            ),
            (&json!("merged"), &json!("w1"), Some(1))
        );
    }

    #[test]
    fn a_first_good_read_after_a_failed_one_logs_nothing() {
        let meta = tempfile::tempdir().unwrap();
        let store = PrListStore::default();
        store.open(meta.path());
        store.put(
            PrListKind::Prs,
            PrListCache {
                at: 1,
                error: Some("offline".into()),
                ..PrListCache::default()
            },
        );

        store.put(
            PrListKind::Prs,
            PrListCache {
                at: 2,
                full_at: Some(2),
                rows: vec![json!({"repo": "o/app", "number": 7, "title": "t", "url": "u"})],
                ..PrListCache::default()
            },
        );

        assert!(!meta.path().join("milestones.json").exists());
    }

    #[test]
    fn a_result_older_than_the_held_list_is_dropped() {
        let store = PrListStore::default();

        let first = store.offer(PrListKind::Prs, cache(20));
        let late = store.offer(PrListKind::Prs, cache(10));

        assert_eq!(
            (first, late, store.rows(PrListKind::Prs)),
            (true, false, vec![json!({"number": 20})])
        );
    }
}
