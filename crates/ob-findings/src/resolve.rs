//! Folding the append-only records into findings with their newest decision.

use std::collections::BTreeMap;

use crate::fields::{Object, at, pair, shown, text};

#[derive(Debug, Clone)]
pub(crate) struct Resolved {
    /// The newest copy, dated by its first sighting.
    pub(crate) record: Object,
    pub(crate) disposition: Option<Object>,
}

#[derive(Debug)]
pub(crate) struct Folded {
    pub(crate) findings: Vec<Resolved>,
    pub(crate) links: Vec<Object>,
}

fn kind_is(record: &Object, kind: &str) -> bool {
    text(record, "kind") == Some(kind)
}

/// Once per workspace and id, in order of first sighting.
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
        let first = order.get(slot);
        let mut copy = record.clone();

        // when and where it was first found outlive a later copy
        copy.extend(["at", "sha"].into_iter().filter_map(|key| {
            let value = first.and_then(|found| found.get(key))?;

            Some((key.to_owned(), value.clone()))
        }));

        if let Some(entry) = order.get_mut(slot) {
            *entry = copy;
        }
    }

    order
}

/// The records of one kind, by workspace and the id or thread they name.
fn named<'rec>(sorted: &'rec [Object], kind: &str) -> BTreeMap<String, Vec<&'rec Object>> {
    let mut decided: BTreeMap<String, Vec<&Object>> = BTreeMap::new();

    for record in sorted.iter().filter(|record| kind_is(record, kind)) {
        decided.entry(pair(record, "id")).or_default().push(record);
    }

    decided
}

/// The finding with its newest triage under keys of its own, so the stored category still counts in the stats.
fn triaged(mut record: Object, triage: &BTreeMap<String, Vec<&Object>>) -> Object {
    if let Some(found) = latest(&record, triage) {
        record.extend(
            [("category", "triageCategory"), ("recommend", "recommend")]
                .into_iter()
                .filter_map(|(from, to)| Some((to.to_owned(), found.get(from)?.clone()))),
        );
    }

    record
}

/// Decisions before the first sighting do not count.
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

pub(crate) fn resolve(mut records: Vec<Object>, since: f64) -> Folded {
    records.sort_by(|left, right| at(left).total_cmp(&at(right)));
    let decided = named(&records, "disposition");
    let triage = named(&records, "finding-triage");
    let findings = newest_copies(&records)
        .into_iter()
        .filter(|record| at(record) >= since)
        .map(|record| triaged(record, &triage))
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
    fn a_later_copy_keeps_the_commit_the_finding_was_first_found_in() {
        let found_in = |at: u32, sha: &str| {
            let mut record = finding("a", at, "s");

            record.insert("sha".to_owned(), json!(sha));
            record
        };
        let folded = resolve(vec![found_in(10, "aaaaaaa"), found_in(30, "bbbbbbb")], 0.0);

        assert_eq!(
            folded
                .findings
                .first()
                .map(|found| shown(&found.record, "sha")),
            Some("aaaaaaa".to_owned())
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
