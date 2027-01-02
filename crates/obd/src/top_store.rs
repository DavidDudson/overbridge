use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ob_proto::state_view::Workspaces;
use serde_json::{Map, Value, json};

use crate::events::Events;
use crate::handler::Reply;

const VIEW_ALL: &str = "/view/top-data";

const VIEW_PREFIX: &str = "/view/top-data/";

pub(crate) const BODY_MAX: usize = 4 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ViewPath<'a> {
    All,
    One(&'a str),
}

#[must_use]
pub(crate) fn view_path(path: &str) -> Option<ViewPath<'_>> {
    if path == VIEW_ALL {
        return Some(ViewPath::All);
    }

    path.strip_prefix(VIEW_PREFIX)
        .filter(|ws| is_segment(ws))
        .map(ViewPath::One)
}

#[must_use]
pub(crate) fn result_ws(path: &str) -> Option<&str> {
    path.strip_prefix(crate::top_run::ROUTE_PREFIX)?
        .strip_suffix("/result")
        .filter(|ws| is_segment(ws))
}

fn is_segment(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|next| next.is_ascii_alphanumeric() || matches!(next, '.' | '_' | '-'))
}

fn at_of(cache: &Value) -> Option<i64> {
    cache.get("at")?.as_i64()
}

#[derive(Debug, Default, Clone)]
pub struct TopStore(
    Arc<Mutex<BTreeMap<String, Arc<Value>>>>,
    Arc<Mutex<BTreeSet<String>>>,
);

impl ob_machine::tops::TopData for TopStore {
    fn top(&self, ws: &str) -> Option<Arc<Value>> {
        Self::get(self, ws)
    }
}

impl TopStore {
    fn held(&self) -> MutexGuard<'_, BTreeMap<String, Arc<Value>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drops the cache of each workspace that was there at the last call and is gone now, so a new one of
    /// the same name never shows it.
    pub fn follow(&self, present: BTreeSet<String>) {
        let mut before = self.1.lock().unwrap_or_else(PoisonError::into_inner);

        self.held()
            .retain(|ws, _| present.contains(ws) || !before.contains(ws));
        *before = present;
    }

    /// `follow` over the workspaces of `state.json`; an unreadable file drops nothing.
    pub fn follow_state(&self, meta: &Path) {
        let Some(state) = std::fs::read_to_string(meta.join("state.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            return;
        };

        match Workspaces::of(&state) {
            Ok(all) => self.follow(all.fields().keys().cloned().collect()),
            Err(error) => crate::state_read::report(&error),
        }
    }

    #[must_use]
    pub fn get(&self, ws: &str) -> Option<Arc<Value>> {
        self.held().get(ws).cloned()
    }

    #[must_use]
    pub fn all(&self) -> BTreeMap<String, Arc<Value>> {
        self.held().clone()
    }

    #[expect(clippy::must_use_candidate, reason = "offering is the effect")]
    pub fn offer(&self, ws: &str, cache: Value) -> bool {
        let mut held = self.held();

        if held.get(ws).and_then(|old| at_of(old)) > at_of(&cache) {
            return false;
        }
        held.insert(ws.to_owned(), Arc::new(cache));

        true
    }

    #[must_use]
    pub(crate) fn age_ms(&self, ws: &str, now_ms: i64) -> i64 {
        self.get(ws)
            .and_then(|cache| at_of(&cache))
            .map_or(i64::MAX, |at| now_ms.saturating_sub(at))
    }

    pub(crate) fn view_reply(&self, path: &ViewPath<'_>) -> Reply {
        match path {
            ViewPath::All => {
                let all: Map<String, Value> = self
                    .all()
                    .into_iter()
                    .map(|(ws, cache)| (ws, Value::clone(&cache)))
                    .collect();

                Reply::json(200, &Value::Object(all))
            }
            ViewPath::One(ws) => self.get(ws).map_or_else(
                || Reply::json(404, &json!({ "error": "no top data yet" })),
                |cache| Reply::json(200, &cache),
            ),
        }
    }

    pub(crate) fn result(&self, ws: &str, body: &[u8], events: &Events) -> Reply {
        let Some(cache) = serde_json::from_slice::<Value>(body)
            .ok()
            .filter(|cache| cache.is_object() && at_of(cache).is_some())
        else {
            return Reply::json(400, &json!({ "error": "bad body" }));
        };

        if self.offer(ws, cache) {
            events.publish(&format!("top:{ws}"));
            events.publish("sidebar");
            events.publish("labels");
            events.publish("work-index");
        }

        Reply::json(200, &json!({ "served": ws }))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::all("/view/top-data", Some(ViewPath::All))]
    #[case::one("/view/top-data/w1", Some(ViewPath::One("w1")))]
    #[case::nested("/view/top-data/w1/x", None)]
    #[case::other_view("/view/top/w1", None)]
    fn view_paths(#[case] path: &str, #[case] want: Option<ViewPath<'_>>) {
        assert_eq!(view_path(path), want);
    }

    #[test]
    fn a_workspace_that_left_loses_its_cache() {
        let store = TopStore::default();
        let kept = store.offer("w1", json!({ "at": 1 })) && store.offer("@prs", json!({ "at": 1 }));

        store.follow(["w1".to_owned()].into());
        store.follow(BTreeSet::new());

        assert_eq!(
            (kept, store.all().into_keys().collect::<Vec<_>>()),
            (true, vec!["@prs".to_owned()])
        );
    }

    #[test]
    fn an_older_result_does_not_replace_a_newer_one() {
        let store = TopStore::default();

        let offered = (
            store.offer("w1", json!({ "at": 5, "title": "new" })),
            store.offer("w1", json!({ "at": 4, "title": "old" })),
        );

        assert_eq!(
            (offered, store.get("w1").map(|cache| cache["title"].clone())),
            ((true, false), Some(json!("new")))
        );
    }
}
