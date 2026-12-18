//! Folding the append-only records into findings with their newest decision: `resolve` of `src/findings.ts`.

use std::collections::BTreeMap;

use crate::fields::{Object, at, pair, shown, text};

/// A finding with the newest decision made about it since it was first seen.
#[derive(Debug, Clone)]
pub(crate) struct Resolved {
    /// The newest copy of the record, dated by its first sighting.
    pub(crate) record: Object,
    pub(crate) disposition: Option<Object>,
}

/// What the store holds once folded.
#[derive(Debug)]
pub(crate) struct Folded {
    pub(crate) findings: Vec<Resolved>,
    pub(crate) links: Vec<Object>,
}

fn kind_is(record: &Object, kind: &str) -> bool {
    text(record, "kind") == Some(kind)
}

/// Each finding once per workspace and id, in the order of its first sighting.
fn newest_copies(sorted: &[Object]) -> Vec<Object> {
    let mut order: Vec<Object> = Vec::new();
    let mut slots: BTreeMap<String, usize> = BTreeMap::new();

    for record in sorted.iter().filter(|record| kind_is(record, "finding")) {
        let key = pair(record, "id");
        let Some(slot) = slots.get(&key).copied() else {
            slots.insert(key, order.len());
            order.push(record.clone());

            continue;
        };
        let first = order.get(slot).and_then(|found| found.get("at")).cloned();
        let mut copy = record.clone();

        if let Some(first_at) = first {
            copy.insert("at".to_owned(), first_at);
        }

        if let Some(entry) = order.get_mut(slot) {
            *entry = copy;
        }
    }

    order
}

fn decisions(sorted: &[Object]) -> BTreeMap<String, Vec<&Object>> {
    let mut decided: BTreeMap<String, Vec<&Object>> = BTreeMap::new();

    for record in sorted
        .iter()
        .filter(|record| kind_is(record, "disposition"))
    {
        decided.entry(pair(record, "id")).or_default().push(record);
    }

    decided
}

/// The newest decision at or after the finding's first sighting, naming it by id or by thread id.
fn latest(record: &Object, decided: &BTreeMap<String, Vec<&Object>>) -> Option<Object> {
    let first = at(record);
    let ws = shown(record, "ws");
    let by_thread = record
        .get("thread")
        .map(|_| format!("{ws}\0{}", shown(record, "thread")));
    let named = decided
        .get(&pair(record, "id"))
        .into_iter()
        .chain(by_thread.and_then(|key| decided.get(&key)))
        .flatten();
    let mut best: Option<&Object> = None;

    for decision in named.filter(|decision| at(decision) >= first) {
        if best.is_none_or(|current| at(decision) >= at(current)) {
            best = Some(decision);
        }
    }

    best.cloned()
}

/// The newest copy of each finding per workspace and id, dated by its first sighting, with the newest disposition made since, and the links.
pub(crate) fn resolve(mut records: Vec<Object>, since: f64) -> Folded {
    records.sort_by(|left, right| at(left).total_cmp(&at(right)));
    let decided = decisions(&records);
    let findings = newest_copies(&records)
        .into_iter()
        .filter(|record| at(record) >= since)
        .map(|record| Resolved {
            disposition: latest(&record, &decided),
            record,
        })
        .collect();
    let links = records
        .iter()
        .filter(|record| kind_is(record, "finding-link"))
        .cloned()
        .collect();

    Folded { findings, links }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;

    fn object(value: &Value) -> Object {
        value.as_object().cloned().unwrap_or_default()
    }

    fn finding(id: &str, at: u32, summary: &str) -> Object {
        object(&json!({"kind": "finding", "id": id, "at": at, "ws": "w", "summary": summary}))
    }

    fn decision(id: &str, at: u32, note: &str) -> Object {
        object(&json!({"kind": "disposition", "id": id, "at": at, "ws": "w", "note": note}))
    }

    fn notes(folded: &Folded) -> Vec<(String, Option<String>)> {
        folded
            .findings
            .iter()
            .map(|found| {
                (
                    shown(&found.record, "summary"),
                    found
                        .disposition
                        .as_ref()
                        .map(|decided| shown(decided, "note")),
                )
            })
            .collect()
    }

    #[test]
    fn a_copy_recorded_again_keeps_its_first_date_and_its_decision() {
        let folded = resolve(
            vec![
                finding("a", 30, "second"),
                finding("a", 10, "first"),
                decision("a", 20, "done"),
            ],
            0.0,
        );

        assert_eq!(
            notes(&folded),
            vec![("second".to_owned(), Some("done".to_owned()))]
        );
        assert_eq!(
            folded.findings.first().map(|found| at(&found.record)),
            Some(10.0)
        );
    }

    #[test]
    fn a_decision_older_than_the_finding_is_ignored() {
        let folded = resolve(
            vec![decision("a", 5, "early"), finding("a", 10, "late")],
            0.0,
        );

        assert_eq!(notes(&folded), vec![("late".to_owned(), None)]);
    }

    #[test]
    fn a_thread_id_names_the_finding_and_the_newest_decision_wins() {
        let mut threaded = finding("a", 10, "x");

        threaded.insert("thread".to_owned(), json!("T"));
        let folded = resolve(
            vec![
                threaded,
                decision("a", 20, "by id"),
                decision("T", 30, "by thread"),
            ],
            0.0,
        );

        assert_eq!(
            notes(&folded),
            vec![("x".to_owned(), Some("by thread".to_owned()))]
        );
    }

    #[test]
    fn findings_first_seen_before_the_window_are_dropped() {
        let folded = resolve(vec![finding("old", 1, "o"), finding("new", 50, "n")], 10.0);

        assert_eq!(notes(&folded), vec![("n".to_owned(), None)]);
    }
}
