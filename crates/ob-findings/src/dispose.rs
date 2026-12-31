//! `findings dispose`: what became of findings.

use std::collections::BTreeSet;

use ob_fs::outcome;
use ob_shellview::holds_secret;
use serde_json::{Map, Value};

use crate::failure::Failure;
use crate::js;
use crate::reasons;
use crate::record::{Disposition, commit_sha};
use crate::store::{Store, safe};

pub(crate) const EXAMPLE: &str = r#"{"id":"a1b2c3d4","outcome":"not-actioned","reason":"incorrect-claim","note":"the caller already validates the input"}"#;

const SHAPE: &str = r#"expected an object like {"id":"a1b2c3d4","outcome":"not-actioned","reason":"incorrect-claim","note":"the call site already validates"}"#;

const OUTCOMES: [&str; 2] = ["actioned", "not-actioned"];

const FIX_KINDS: [&str; 2] = ["as-suggested", "different"];

const NOTE_MAX: usize = 240;

const NOTE_MIN: usize = 8;

const IGNORED_NOTE_MIN: usize = 24;

fn text<'obj>(object: &'obj Map<String, Value>, key: &str) -> Option<&'obj str> {
    object.get(key).and_then(Value::as_str)
}

/// `JSON.stringify(value ?? "")`.
fn shown_or_empty(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "\"\"".to_owned(),
        Some(other) => js::stringify(Some(other)),
    }
}

fn pick(options: &[&'static str], value: Option<&Value>) -> Option<&'static str> {
    let wanted = value.and_then(Value::as_str)?;

    options.iter().copied().find(|option| *option == wanted)
}

fn basics(
    object: &Map<String, Value>,
    id: &str,
    outcome: Option<&'static str>,
    note: &str,
) -> Option<String> {
    let length = js::utf16_len(note);

    if id.is_empty() {
        Some(format!(
            "a disposition needs an id (the finding's id or its thread id), got {}",
            js::stringify(object.get("id"))
        ))
    } else if outcome.is_none() {
        Some(format!(
            "{id}: outcome must be actioned or not-actioned, got {}",
            js::stringify(object.get("outcome"))
        ))
    } else if length < NOTE_MIN {
        Some(format!(
            "{id}: note is required, one line saying why (at least {NOTE_MIN} characters), got {}",
            shown_or_empty(object.get("note"))
        ))
    } else if length > NOTE_MAX {
        Some(format!(
            "{id}: note is {length} characters. Keep it to one line of at most {NOTE_MAX}"
        ))
    } else {
        None
    }
}

fn reason_fault(
    object: &Map<String, Value>,
    outcome: &str,
    reason: Option<&'static str>,
    id: &str,
    note: &str,
) -> Option<String> {
    if outcome == "actioned" {
        let given = object
            .get("reason")
            .filter(|value| value.as_str() != Some(""));

        return given.map(|value| {
            format!(
                "{id}: an actioned finding takes no reason, got {}. To say how, use fix as-suggested|different",
                js::stringify(Some(value))
            )
        });
    }

    match reason {
        None => Some(format!(
            "{id}: a not-actioned finding needs a reason. It must be one of: {} (overbridge findings taxonomy explains each), got {}",
            reasons::REASON_IDS.join(", "),
            shown_or_empty(object.get("reason"))
        )),
        Some("ignored") if js::utf16_len(note) < IGNORED_NOTE_MIN => Some(format!(
            "{id}: ignored is the last resort. In the note (at least {IGNORED_NOTE_MIN} characters), say why no more specific reason fits, or pick one that does."
        )),
        Some(_) => None,
    }
}

fn apply_extras(
    disposition: &mut Disposition,
    object: &Map<String, Value>,
    reason: Option<&'static str>,
) -> Option<String> {
    if let Some(given) = object.get("fix") {
        let fix = pick(&FIX_KINDS, Some(given));

        if fix.is_none() || disposition.outcome != "actioned" {
            return Some(format!(
                "{}: fix is as-suggested or different and goes with actioned, got {}",
                disposition.id,
                js::stringify(Some(given))
            ));
        }
        disposition.fix = fix;
    }

    if let Some(given) = object.get("fixSha") {
        let fix_sha = given.as_str().and_then(commit_sha);

        if fix_sha.is_none() || disposition.outcome != "actioned" {
            return Some(format!(
                "{}: fixSha is a commit SHA (7 to 40 hex digits) and goes with actioned, got {}",
                disposition.id,
                js::stringify(Some(given))
            ));
        }
        disposition.fix_sha = fix_sha;
    }

    let duplicate_of = js::trim(text(object, "duplicateOf").unwrap_or_default());

    if duplicate_of.is_empty() {
        return None;
    }

    if reason != Some("duplicate") {
        return Some(format!(
            "{}: duplicateOf goes with reason duplicate",
            disposition.id
        ));
    }
    disposition.duplicate_of = Some(duplicate_of.to_owned());

    None
}

fn disposition_from(
    raw: &Value,
    ws: &str,
    now: u64,
    by: &'static str,
) -> Result<Disposition, Failure> {
    let Some(object) = raw.as_object() else {
        return Err(Failure(format!(
            "{SHAPE}, got {}",
            js::stringify(Some(raw))
        )));
    };
    let id = js::trim(text(object, "id").unwrap_or_default());
    let outcome = pick(&OUTCOMES, object.get("outcome"));
    let reason = object
        .get("reason")
        .and_then(Value::as_str)
        .and_then(reasons::find);
    let note = js::one_line(text(object, "note").unwrap_or_default());

    if let Some(error) = basics(object, id, outcome, &note) {
        return Err(Failure(error));
    }
    let Some(outcome) = outcome else {
        return Err(Failure(String::new()));
    };
    let mut disposition = Disposition {
        kind: "disposition",
        at: now,
        ws: ws.to_owned(),
        id: id.to_owned(),
        outcome,
        note: note.clone(),
        by,
        fix: None,
        duplicate_of: None,
        reason: None,
        fix_sha: None,
    };

    if let Some(fault) = reason_fault(object, outcome, reason, id, &note)
        .or_else(|| apply_extras(&mut disposition, object, reason))
    {
        return Err(Failure(fault));
    }

    if outcome == "not-actioned" {
        disposition.reason = reason;
    }

    Ok(disposition)
}

/// The line saying how the finding `id` was fixed, held to a disposition note's limits; a secret is blanked.
///
/// # Errors
/// The note is too short or too long.
pub fn fix_note(id: &str, note: &str) -> Result<String, NoteFault> {
    let note = js::one_line(note);
    let object = Map::from_iter([("note".to_owned(), Value::String(note.clone()))]);

    match basics(&object, id, Some("actioned"), &note) {
        Some(fault) => Err(NoteFault(fault)),
        None if holds_secret(&note) => Ok("[redacted]".to_owned()),
        None => Ok(note),
    }
}

/// Why a fix note was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteFault(String);

impl std::fmt::Display for NoteFault {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

impl std::error::Error for NoteFault {}

/// What became of the local review's findings, for the workspace's outcome record. Best effort.
fn keep_outcome(done: &[Disposition], ws: &str, now: u64, by: &str, store: &Store) {
    let reasons: Vec<String> = done
        .iter()
        .map(|found| {
            let said = found.reason.map_or_else(
                || found.note.clone(),
                |reason| format!("{reason}: {}", found.note),
            );

            if holds_secret(&said) {
                "[redacted]".to_owned()
            } else {
                said
            }
        })
        .collect();
    let became: Vec<_> = done
        .iter()
        .zip(&reasons)
        .map(|(found, reason)| {
            let disposition = match (found.outcome, found.reason) {
                ("actioned", _) => outcome::Disposition::Fixed,
                (_, Some("left-unfixed" | "deferred-followup")) => outcome::Disposition::Open,
                _ => outcome::Disposition::Dismissed,
            };

            (found.id.as_str(), disposition, Some(reason.as_str()))
        })
        .collect();

    let decider = if by == "user" {
        outcome::Decider::You
    } else {
        outcome::Decider::Agent
    };

    drop(outcome::dispose(store.meta(), ws, now, decider, &became));
}

/// All items or none, decided by `by`. An agent leaving a finding undone never replaces the user's decision.
pub(crate) fn dispose(
    items: &[Value],
    ws: &str,
    now: u64,
    by: &'static str,
    store: &Store,
) -> Result<String, Failure> {
    // a finding of another or removed workspace holds a PR back too, so it is decided where it is stored
    let holders: Vec<(String, BTreeSet<String>)> = store
        .workspaces()
        .into_iter()
        .filter(|stem| *stem != safe(ws))
        .chain([ws.to_owned()])
        .map(|holder| {
            let known = store.known(&holder);

            (holder, known)
        })
        .collect();
    let mut done: Vec<Disposition> = Vec::new();
    let mut problems: Vec<String> = Vec::new();

    for raw in items {
        match disposition_from(raw, ws, now, by) {
            Err(Failure(error)) => problems.push(error),
            Ok(found) if !holders.iter().any(|(_, known)| known.contains(&found.id)) => problems.push(format!(
                "{}: no such finding in {ws}. Ids come from review aggregate's summary or findings ingest (findings ls lists them)",
                found.id
            )),
            Ok(found) => done.push(found),
        }
    }

    if !problems.is_empty() {
        return Err(Failure(problems.join("\n")));
    }
    let mut kept: BTreeSet<String> = BTreeSet::new();

    for (holder, known) in &holders {
        let user_decided = store.user_decided(holder);
        let theirs: Vec<Disposition> = items
            .iter()
            .filter_map(|raw| disposition_from(raw, holder, now, by).ok())
            .filter(|found| {
                // panel ids name no branch, so another branch's finding may share one
                known.contains(&found.id)
                    && (holder.as_str() == ws
                        || store
                            .placement(ws, &found.id)
                            .is_none_or(|ours| store.placement(holder, &found.id) == Some(ours)))
            })
            .filter(|found| {
                let replaces = by == "agent"
                    && found.outcome == "not-actioned"
                    && user_decided.contains(&found.id);

                if replaces {
                    kept.insert(found.id.clone());
                }
                !replaces
            })
            .collect();

        store.append(holder, &theirs)?;
        keep_outcome(&theirs, holder, now, by, store);
    }
    done.retain(|found| !kept.contains(&found.id));
    let count = |outcome: &str| done.iter().filter(|found| found.outcome == outcome).count();
    let left = match kept.len() {
        0 => String::new(),
        held => format!("; {held} kept the user's decision"),
    };

    Ok(format!(
        "recorded {} disposition(s): {} actioned, {} not actioned{left}",
        done.len(),
        count("actioned"),
        count("not-actioned")
    ))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_finding_stored_by_another_workspace_is_decided_there() {
        let root = tempfile::tempdir().expect("root");
        let store = Store::new(root.path());
        let finding = json!({"kind": "finding", "id": "theirs", "at": 1, "ws": "gone",
            "repo": "app", "branch": "feat", "file": "a.rs", "line": 3});

        store
            .append("gone", &[finding])
            .map_err(|failure| failure.0)
            .expect("stored");

        let item = json!({"id": "theirs", "outcome": "actioned", "note": "long enough note"});

        dispose(&[item], "here", 2, "agent", &store)
            .map_err(|failure| failure.0)
            .expect("disposed");

        assert_eq!(
            crate::undecided::undecided(root.path(), "gone", &["app"], "feat", None),
            []
        );
    }

    #[test]
    fn a_decision_leaves_another_branchs_finding_of_the_same_id_open() {
        let root = tempfile::tempdir().expect("root");
        let store = Store::new(root.path());

        for (ws, branch) in [("here", "mine"), ("there", "theirs")] {
            let finding = json!({"kind": "finding", "id": "same", "at": 1, "ws": ws,
                "repo": "app", "branch": branch, "file": "a.rs", "line": 3});

            store
                .append(ws, &[finding])
                .map_err(|failure| failure.0)
                .expect("stored");
        }
        let item = json!({"id": "same", "outcome": "actioned", "note": "long enough note"});

        dispose(&[item], "here", 2, "agent", &store)
            .map_err(|failure| failure.0)
            .expect("disposed");

        let held = crate::undecided::undecided(root.path(), "there", &["app"], "theirs", None);

        assert_eq!(held.len(), 1);
    }

    #[test]
    fn an_agent_skip_never_replaces_the_users_decision() {
        let root = tempfile::tempdir().expect("root");
        let store = Store::new(root.path());
        let finding = json!({"kind": "finding", "id": "a", "at": 1, "ws": "w", "thread": "T"});

        store
            .append("w", &[finding])
            .map_err(|failure| failure.0)
            .expect("stored");
        let user = json!({"id": "a", "outcome": "actioned", "note": "long enough note"});

        dispose(&[user], "w", 2, "user", &store)
            .map_err(|failure| failure.0)
            .expect("user");
        let agent = json!({"id": "T", "outcome": "not-actioned", "reason": "outdated",
            "note": "long enough note"});
        let said = dispose(&[agent], "w", 3, "agent", &store)
            .map_err(|failure| failure.0)
            .expect("agent");

        assert_eq!(
            said,
            "recorded 0 disposition(s): 0 actioned, 0 not actioned; 1 kept the user's decision"
        );
    }

    #[test]
    fn a_fix_sha_goes_only_with_an_actioned_finding() {
        let table = [
            ("actioned", "4BE07AA", Some(Some("4be07aa".to_owned()))),
            ("actioned", "main", None),
            ("not-actioned", "4be07aa", None),
        ];

        for (outcome, sha, want) in table {
            let reason = (outcome == "not-actioned").then_some("outdated");
            let mut raw =
                json!({"id": "a", "outcome": outcome, "note": "long enough note", "fixSha": sha});

            if let (Some(given), Some(fields)) = (reason, raw.as_object_mut()) {
                fields.insert("reason".to_owned(), json!(given));
            }

            assert_eq!(
                disposition_from(&raw, "w", 1, "agent")
                    .ok()
                    .map(|made| made.fix_sha),
                want,
                "{outcome} {sha}"
            );
        }
    }
}
