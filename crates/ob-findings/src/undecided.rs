//! The findings of a branch that nobody has decided on yet, which hold back shipping it.

use std::path::Path;

use ob_proto::state_view::{self, Record, StateError, Workspaces};
use serde_json::{Map, Value};

use crate::resolve::resolve;
use crate::store::Store;

/// A finding with no decision, or one left as `needs-human`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undecided {
    pub id: String,
    pub file: String,
    pub line: u64,
}

fn text<'rec>(record: &'rec Map<String, Value>, key: &str) -> Option<&'rec str> {
    record.get(key).and_then(Value::as_str)
}

/// The undecided findings of `branch` in the workspace `ws`, for a repo known by any of `repos`. A review thread's
/// finding names a PR and no branch, so it counts only for that `pr`.
#[must_use]
pub fn undecided(
    meta: &Path,
    ws: &str,
    repos: &[&str],
    branch: &str,
    pr: Option<u64>,
) -> Vec<Undecided> {
    held(Store::new(meta).read(ws), repos, branch, pr)
}

/// [`undecided`] over every workspace, for a PR that may be another workspace's or a removed one's.
///
/// A finding counts only when it names one of `repos` and either this branch or PR, or its workspace claims the branch.
///
/// # Errors
///
/// `state.json` is unreadable, or a value read from it has the wrong shape.
pub fn undecided_anywhere(
    meta: &Path,
    repos: &[&str],
    branch: &str,
    pr: Option<u64>,
) -> Result<Vec<Undecided>, StateError> {
    let store = Store::new(meta);
    let state = state_view::read(std::fs::read_to_string(meta.join("state.json")))?;
    let workspaces = state.as_ref().map(Workspaces::of).transpose()?;
    workspaces.map(Workspaces::check).transpose()?;
    let claims_branch = |ws: &str| -> Result<bool, StateError> {
        let claimed = workspaces
            .map(|all| all.record(ws))
            .transpose()?
            .flatten()
            .map(Record::claims)
            .transpose()?
            .unwrap_or_default();

        claimed.into_iter().try_fold(false, |found, claim| {
            Ok(found || named(repos, claim.repo()) && claim.branch()? == Some(branch))
        })
    };

    let held = store
        .workspaces()
        .iter()
        .map(|ws| {
            let claims = claims_branch(ws)?;
            let relevant = store
                .read(ws)
                .into_iter()
                .filter(|record| {
                    let of = record.get("pr").and_then(Value::as_u64);
                    let placed = record.contains_key("branch") || of.is_some();
                    let same_pr = of.zip(pr).is_none_or(|(of, pr)| of == pr);

                    text(record, "kind") != Some("finding")
                        || same_pr && (claims || placed && record.contains_key("repo"))
                })
                .collect();

            Ok(held(relevant, repos, branch, pr))
        })
        .collect::<Result<Vec<_>, StateError>>()?;

    Ok(held.into_iter().flatten().collect())
}

fn named(repos: &[&str], found: &str) -> bool {
    repos.iter().any(|repo| repo.eq_ignore_ascii_case(found))
}

/// Why `branch` may not ship while `held` has findings.
#[must_use]
pub fn refusal(branch: &str, held: &[Undecided]) -> Option<String> {
    let listed: Vec<String> = held
        .iter()
        .map(|found| format!("  {} {}:{}", found.id, found.file, found.line))
        .collect();

    (!held.is_empty()).then(|| {
        format!(
            "{branch} has {} undecided finding(s):\n{}\nDecide each with the findings_dispose tool: actioned, or not-actioned with a reason. needs-human is not a decision.",
            held.len(),
            listed.join("\n")
        )
    })
}

fn held(
    records: Vec<Map<String, Value>>,
    repos: &[&str],
    branch: &str,
    pr: Option<u64>,
) -> Vec<Undecided> {
    let shipped = |record: &Map<String, Value>| {
        let ours = text(record, "repo").is_none_or(|found| named(repos, found));
        let here = text(record, "branch").map_or_else(
            || {
                record
                    .get("pr")
                    .and_then(Value::as_u64)
                    .is_none_or(|of| pr == Some(of))
            },
            |found| found == branch,
        );

        ours && here
    };

    resolve(records, 0.0)
        .findings
        .into_iter()
        .filter(|found| shipped(&found.record))
        .filter(|found| {
            found
                .disposition
                .as_ref()
                .is_none_or(|decision| text(decision, "reason") == Some("needs-human"))
        })
        .map(|found| Undecided {
            id: text(&found.record, "id").unwrap_or_default().to_owned(),
            file: text(&found.record, "file").unwrap_or_default().to_owned(),
            line: found
                .record
                .get("line")
                .and_then(Value::as_u64)
                .unwrap_or_default(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_branch_is_held_by_what_nobody_decided() {
        let root = tempfile::tempdir().expect("root");
        let finding = |id: &str, branch: Option<&str>| {
            let mut line = json!({"kind": "finding", "id": id, "at": 1, "ws": "w",
                "repo": "app", "file": "a.rs", "line": 3});

            if let (Some(branch), Some(fields)) = (branch, line.as_object_mut()) {
                fields.insert("branch".to_owned(), json!(branch));
            }

            line
        };
        let decided = |id: &str, outcome: &str, reason: &str| json!({"kind": "disposition", "id": id, "at": 2, "ws": "w", "outcome": outcome, "reason": reason});

        let stored = Store::new(root.path()).append(
            "w",
            &[
                finding("open", Some("feat")),
                finding("thread", None),
                finding("human", Some("feat")),
                finding("fixed", Some("feat")),
                finding("dismissed", Some("feat")),
                finding("elsewhere", Some("other")),
                json!({"kind": "finding", "id": "own-pr", "at": 1, "ws": "w", "repo": "app-service", "pr": 7}),
                json!({"kind": "finding", "id": "other-pr", "at": 1, "ws": "w", "repo": "app", "pr": 8}),
                decided("human", "not-actioned", "needs-human"),
                decided("fixed", "actioned", ""),
                decided("dismissed", "not-actioned", "outdated"),
            ],
        );

        stored.map_err(|failure| failure.0).expect("stored");

        let held: Vec<String> =
            undecided(root.path(), "w", &["app", "app-service"], "feat", Some(7))
                .into_iter()
                .map(|found| found.id)
                .collect();

        assert_eq!(held, ["open", "thread", "human", "own-pr"]);
    }

    #[test]
    fn every_workspace_counts_what_names_the_branch_or_pr() {
        let root = tempfile::tempdir().expect("root");
        let store = Store::new(root.path());

        let claim = json!({"workspaces": {"c": {"repos": {"app": {"branch": "feat"}}}}});

        std::fs::write(root.path().join("state.json"), claim.to_string()).expect("state");

        for (ws, line) in [
            (
                "c",
                json!({"kind": "finding", "id": "claimed", "at": 1, "ws": "c", "repo": "app"}),
            ),
            (
                "a",
                json!({"kind": "finding", "id": "earlier-pr", "at": 1, "ws": "a", "repo": "app", "branch": "feat", "pr": 3}),
            ),
            (
                "a",
                json!({"kind": "finding", "id": "no-repo", "at": 1, "ws": "a", "pr": 7}),
            ),
            (
                "a",
                json!({"kind": "finding", "id": "there", "at": 1, "ws": "a", "repo": "app", "branch": "feat"}),
            ),
            (
                "b",
                json!({"kind": "finding", "id": "thread", "at": 1, "ws": "b", "repo": "app", "pr": 7}),
            ),
            (
                "b",
                json!({"kind": "finding", "id": "nowhere", "at": 1, "ws": "b", "repo": "app"}),
            ),
            (
                "b",
                json!({"kind": "finding", "id": "other-repo", "at": 1, "ws": "b", "repo": "lib", "branch": "feat"}),
            ),
        ] {
            store
                .append(ws, &[line])
                .map_err(|failure| failure.0)
                .expect("stored");
        }

        let held: Vec<String> = undecided_anywhere(root.path(), &["App"], "feat", Some(7))
            .expect("state")
            .into_iter()
            .map(|found| found.id)
            .collect();

        assert_eq!(held, ["there", "thread", "claimed"]);
        assert_eq!(refusal("feat", &[]), None);
    }

    #[test]
    fn a_damaged_state_is_reported() {
        let root = tempfile::tempdir().expect("root");
        std::fs::write(root.path().join("state.json"), "not json").expect("state");
        let found = undecided_anywhere(root.path(), &["app"], "feat", None);

        assert_eq!(
            found.err().map(|fault| fault.to_string()),
            Some("state.json: expected ident at line 1 column 2".to_owned())
        );
    }

    #[test]
    fn a_damaged_claim_is_reported_without_findings() {
        let root = tempfile::tempdir().expect("root");
        let state = r#"{"workspaces":{"w":{"repos":{"app":1}}}}"#;
        std::fs::write(root.path().join("state.json"), state).expect("state");
        let found = undecided_anywhere(root.path(), &["app"], "feat", None);

        assert_eq!(
            found.err().map(|fault| fault.to_string()),
            Some("state.json: workspaces.w.repos.app is a number, not a mapping".to_owned())
        );
    }
}
