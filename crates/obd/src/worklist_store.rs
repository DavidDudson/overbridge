use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ob_cli::worklist_guess;
use ob_cli::worklist_refresh::{Read, merge};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::events::Events;
use crate::handler::{Core, Reply};

pub(crate) const RESULT_ROUTE: &str = "/refresh/worklist/result";

pub(crate) const BODY_MAX: usize = 4 * 1024 * 1024;

const RETRY: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
struct Held {
    doc: Option<Arc<Value>>,
    at: i64,
    tried: Option<Instant>,
    revision: u64,
    /// Where the answers to guessed blockers are; none serves the rows as read.
    meta: Option<PathBuf>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct WorklistStore(Arc<Mutex<Held>>);

#[derive(Deserialize)]
struct Batch {
    at: i64,
    notes: Vec<String>,
    reads: Vec<Read>,
}

impl WorklistStore {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn rows(&self) -> Option<Arc<Value>> {
        self.held().doc.clone()
    }

    pub(crate) fn serve_from(&self, meta: PathBuf) {
        self.held().meta = Some(meta);
    }

    /// The rows as served: what was read, with the user's answers applied.
    pub(crate) fn served(&self) -> Option<Arc<Value>> {
        let (doc, meta) = {
            let held = self.held();

            (held.doc.clone()?, held.meta.clone())
        };

        Some(match meta {
            Some(meta) => Arc::new(worklist_guess::apply(&doc, &worklist_guess::read(&meta))),
            None => doc,
        })
    }

    pub(crate) fn merge(&self, notes: &[String], reads: Vec<Read>, at: i64) -> bool {
        let mut held = self.held();

        if held.doc.is_some() && held.at > at {
            return false;
        }
        let doc = merge(held.doc.as_deref(), notes, reads, at);
        let changed = held.doc.as_deref() != Some(&doc);

        held.doc = Some(Arc::new(doc));
        held.at = at;
        held.revision = held.revision.saturating_add(u64::from(changed));

        changed
    }

    pub(crate) fn revision(&self) -> u64 {
        self.held().revision
    }

    fn claim_refresh(&self, now: Instant) -> bool {
        let mut held = self.held();
        let due = held.doc.is_none()
            && held
                .tried
                .is_none_or(|tried| now.saturating_duration_since(tried) >= RETRY);

        if due {
            held.tried = Some(now);
        }

        due
    }

    pub(crate) fn rows_reply(&self) -> Reply {
        self.served().map_or_else(
            || Reply::json(404, &json!({ "error": "no work list yet" })),
            |doc| Reply::json(200, &doc),
        )
    }

    pub(crate) fn result(&self, body: &[u8], events: &Events) -> Reply {
        let Ok(batch) = serde_json::from_slice::<Batch>(body) else {
            return Reply::json(400, &json!({ "error": "bad body" }));
        };

        if self.merge(&batch.notes, batch.reads, batch.at) {
            events.publish("worklist");
        }

        let rows = self
            .rows()
            .and_then(|doc| doc.get("rows").and_then(Value::as_array).map(Vec::len))
            .unwrap_or_default();

        Reply::json(200, &json!({ "served": batch.at, "rows": rows }))
    }
}

pub(crate) fn warm(core: &Arc<Core>, path: &str) {
    if !matches!(path, "/view/worklist" | "/view/worklist/rows")
        || core.worklist().is_none()
        || !core.worklist_store().claim_refresh(Instant::now())
    {
        return;
    }
    let core = Arc::clone(core);

    drop(tokio::spawn(async move {
        if let Some(handle) = core.worklist() {
            let _reply =
                crate::worklist_run::answer(handle, core.worklist_store(), core.events(), false)
                    .await;
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(repo: &str, url: &str) -> Value {
        json!({"repo":repo,"id":"1","title":"t","url":url,"status":"todo","labels":[],"blockedBy":[],"updatedAt":"x"})
    }

    fn read(url: &str) -> Vec<Read> {
        vec![Read {
            rows: vec![row("app", url)],
            ..Read::default()
        }]
    }

    fn held(store: &WorklistStore) -> (Value, Value) {
        let doc = store.rows().expect("held");

        (doc["at"].clone(), doc["rows"][0]["url"].clone())
    }

    #[test]
    fn a_result_older_than_the_held_one_is_dropped() {
        let store = WorklistStore::default();

        let first = store.merge(&[], read("new"), 20);
        let late = store.merge(&[], read("old"), 10);

        assert_eq!(
            (first, late, held(&store)),
            (true, false, (json!(20), json!("new")))
        );
    }

    #[test]
    fn a_repo_that_failed_in_a_handed_result_keeps_its_held_rows() {
        let (store, events) = (WorklistStore::default(), Events::default());
        let body =
            |at: i64, reads: Vec<Read>| json!({"at": at, "notes": [], "reads": reads}).to_string();
        let failed = vec![Read {
            failed: vec!["app".to_owned()],
            ..Read::default()
        }];

        store.result(body(10, read("kept")).as_bytes(), &events);
        let reply = store.result(body(20, failed).as_bytes(), &events);

        assert_eq!(
            (reply.status, reply.body, held(&store)),
            (
                200,
                r#"{"served":20,"rows":1}"#.to_owned(),
                (json!(20), json!("kept"))
            )
        );
    }

    #[test]
    fn a_saved_answer_is_served_after_a_refresh() {
        let dir = tempfile::tempdir().expect("a folder");
        let store = WorklistStore::default();
        let guessed = |at| {
            let mut blocked = row("app", "u");
            blocked["guesses"] = json!([{"id": "app#2", "quote": "after #2"}]);
            let mut other = row("app", "u");
            other["id"] = json!("2");
            let reads = vec![Read {
                rows: vec![blocked, other],
                ..Read::default()
            }];

            store.merge(&[], reads, at);
        };

        store.serve_from(dir.path().to_path_buf());
        worklist_guess::run(dir.path(), &["app#1", "app#2", "link"], false).expect("saved");
        guessed(10);
        guessed(20);

        let served = store.served().expect("held");

        assert_eq!(
            (
                &served["rows"][0]["blockedBy"],
                &served["rows"][0]["guesses"]
            ),
            (&json!(["app#2"]), &json!([]))
        );
    }

    #[test]
    fn an_empty_store_asks_for_one_refresh_a_minute() {
        let store = WorklistStore::default();
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);

        let asked = [0, 59, 60].map(|secs| store.claim_refresh(at(secs)));
        store.merge(&[], Vec::new(), 1);

        assert_eq!(
            (asked, store.claim_refresh(at(600))),
            ([true, false, true], false)
        );
    }
}
