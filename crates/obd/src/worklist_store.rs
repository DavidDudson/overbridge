use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ob_refresh::worklist_board::Scope;
use ob_refresh::worklist_guess;
use ob_refresh::worklist_levels;
use ob_refresh::worklist_refresh::{Read, merge};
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
    published: u64,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct WorklistStore(Arc<Mutex<Held>>);

/// The held lists: the configured one, and one for each scope a frontend chose.
#[derive(Debug, Default, Clone)]
pub(crate) struct WorklistStores {
    configured: WorklistStore,
    assigned: WorklistStore,
    unassigned: WorklistStore,
    all: WorklistStore,
}

impl WorklistStores {
    pub(crate) const fn of(&self, scope: Option<Scope>) -> &WorklistStore {
        match scope {
            None => &self.configured,
            Some(Scope::Assigned) => &self.assigned,
            Some(Scope::Unassigned) => &self.unassigned,
            Some(Scope::All) => &self.all,
        }
    }

    pub(crate) fn serve_from(&self, meta: &std::path::Path) {
        for store in [
            &self.configured,
            &self.assigned,
            &self.unassigned,
            &self.all,
        ] {
            store.serve_from(meta.to_path_buf());
        }
    }

    /// The list a view of `scope` reads. A scoped one also names the configured list's viewers: a read
    /// of everyone's Jira tickets does not learn the user's display name.
    pub(crate) fn rows(&self, scope: Option<Scope>) -> Option<Arc<Value>> {
        let doc = self.of(scope).served()?;

        Some(match (scope, self.configured.rows()) {
            (Some(_), Some(known)) => with_names(
                &doc,
                "viewers",
                strings(&known, "viewers").map(str::to_owned),
            ),
            _ => doc,
        })
    }

    /// `GET /view/worklist/rows`. The configured list also names the tickets only a scoped list holds,
    /// so that their silences are not pruned.
    pub(crate) fn rows_reply(&self, scope: Option<Scope>) -> Reply {
        let doc = match scope {
            None => self.rows(None).map(|doc| {
                let listed: BTreeSet<&str> = urls(&doc).collect();
                let elsewhere: Vec<String> = [&self.assigned, &self.unassigned, &self.all]
                    .into_iter()
                    .filter_map(WorklistStore::rows)
                    .flat_map(|other| urls(&other).map(str::to_owned).collect::<Vec<_>>())
                    .filter(|url| !listed.contains(url.as_str()))
                    .collect();

                with_names(&doc, "listedElsewhere", elsewhere)
            }),
            Some(_) => self.rows(scope),
        };

        doc.map_or_else(
            || Reply::json(404, &json!({ "error": "no work list yet" })),
            |doc| Reply::json(200, &doc),
        )
    }
}

fn strings<'a>(doc: &'a Value, key: &str) -> impl Iterator<Item = &'a str> {
    doc.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

fn urls(doc: &Value) -> impl Iterator<Item = &str> {
    doc.get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| row.get("url")?.as_str())
}

/// `doc` with `more` added to the names at `key`, sorted; `doc` itself when there is nothing to name.
fn with_names(doc: &Arc<Value>, key: &str, more: impl IntoIterator<Item = String>) -> Arc<Value> {
    let names: BTreeSet<String> = strings(doc, key).map(str::to_owned).chain(more).collect();
    let mut next = Value::clone(doc);

    match next.as_object_mut() {
        Some(fields) if !names.is_empty() => {
            fields.insert(key.to_owned(), json!(names));

            Arc::new(next)
        }
        _ => Arc::clone(doc),
    }
}

/// The `scope` of a query; a value it does not name is refused.
pub(crate) fn scope_of(query: Option<&str>) -> Result<Option<Scope>, Reply> {
    query
        .and_then(|query| {
            query
                .split('&')
                .find_map(|part| part.strip_prefix("scope="))
        })
        .map(|name| {
            Scope::parse(name).ok_or_else(|| Reply::json(400, &json!({ "error": "bad scope" })))
        })
        .transpose()
}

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
            Some(meta) => {
                let mut served = worklist_guess::apply(&doc, &worklist_guess::read(&meta));
                let levels = worklist_levels::read(&meta);

                if let Some(fields) = served.as_object_mut().filter(|_| !levels.is_empty()) {
                    fields.insert("levels".to_owned(), json!(levels));
                }

                Arc::new(served)
            }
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

    /// Whether the list changed since the last call.
    pub(crate) fn take_change(&self) -> bool {
        let mut held = self.held();
        let changed = held.published != held.revision;

        held.published = held.revision;

        changed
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

    pub(crate) fn result(&self, body: &[u8], events: &Events) -> Reply {
        let Ok(batch) = serde_json::from_slice::<Batch>(body) else {
            return Reply::json(400, &json!({ "error": "bad body" }));
        };

        if self.merge(&batch.notes, batch.reads, batch.at) {
            events.publish("worklist");
            events.publish("work-index");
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
            let _reply = crate::worklist_run::answer(
                handle,
                core.worklist_store(),
                core.events(),
                None,
                false,
            )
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

    #[test]
    fn a_scoped_list_learns_viewers_and_the_configured_rows_name_the_links_only_it_holds() {
        let stores = WorklistStores::default();
        let mine = vec![Read {
            rows: vec![row("app", "u1")],
            viewers: vec!["Ann B".to_owned()],
            ..Read::default()
        }];
        let mut everyone = read("u1");
        everyone[0].rows.push(row("app", "u2"));
        stores.of(None).merge(&[], mine, 1);
        stores.of(Some(Scope::All)).merge(&[], everyone, 1);

        let body =
            |scope| serde_json::from_str::<Value>(&stores.rows_reply(scope).body).expect("json");

        assert_eq!(
            (
                body(None)["listedElsewhere"].clone(),
                body(Some(Scope::All))["viewers"].clone(),
                stores.of(None).rows().expect("held").get("listedElsewhere")
            ),
            (json!(["u2"]), json!(["Ann B"]), None)
        );
    }

    fn held(store: &WorklistStore) -> (Value, Value) {
        let doc = store.rows().expect("held");

        (doc["at"].clone(), doc["rows"][0]["url"].clone())
    }

    #[rstest::rstest]
    #[case::none(None, Ok(None))]
    #[case::other_keys(Some("force=1"), Ok(None))]
    #[case::named(Some("force=1&scope=all"), Ok(Some(Scope::All)))]
    #[case::unknown(Some("scope=mine"), Err(400))]
    fn a_query_names_a_known_scope(
        #[case] query: Option<&str>,
        #[case] scope: Result<Option<Scope>, u16>,
    ) {
        assert_eq!(scope_of(query).map_err(|reply| reply.status), scope);
    }

    #[test]
    fn a_chosen_scope_is_held_apart_from_the_configured_list() {
        let stores = WorklistStores::default();

        stores.of(Some(Scope::All)).merge(&[], read("all"), 1);

        assert_eq!(
            (stores.of(None).rows(), held(stores.of(Some(Scope::All))).1),
            (None, json!("all"))
        );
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
        worklist_guess::save(dir.path(), "app#1", "app#2", true).expect("saved");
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
