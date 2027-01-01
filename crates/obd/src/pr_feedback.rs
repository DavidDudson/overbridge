//! The comments of a pending review the user submits from the window, kept as findings of the workspace that holds the PR.

use ob_findings::human::{Note, record_notes};
use ob_forge::Graphql;
use ob_proto::state_view::{Claim, Record, Workspaces};
use serde_json::Value;

/// The store for a PR no workspace holds: `findings stats` reads every store.
const NO_WORKSPACE: &str = "@prs";

fn list<'a>(node: &'a Value, pointer: &str) -> &'a [Value] {
    node.pointer(pointer)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn notes_of(reply: &Value, repo: &str, number: u64) -> Vec<Note> {
    let name = repo.rsplit('/').next().map(str::to_owned);

    list(reply, "/data/repository/pullRequest/reviewThreads/nodes")
        .iter()
        .flat_map(|thread| {
            list(thread, "/comments/nodes")
                .iter()
                .filter(|comment| {
                    comment.pointer("/state").and_then(Value::as_str) == Some("PENDING")
                })
                .map(|comment| Note {
                    file: thread
                        .pointer("/path")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    line: comment
                        .pointer("/originalLine")
                        .and_then(Value::as_u64)
                        .or_else(|| thread.pointer("/line").and_then(Value::as_u64))
                        .unwrap_or_default(),
                    body: comment
                        .pointer("/body")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    sha: comment
                        .pointer("/originalCommit/oid")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    repo: name.clone(),
                    pr: Some(number),
                })
        })
        .filter(|note| !note.body.trim().is_empty())
        .collect()
}

/// The comment a submitted review carries on no line.
pub(crate) fn body_note(repo: &str, number: u64, body: &str) -> Option<Note> {
    (!body.trim().is_empty()).then(|| Note {
        file: String::new(),
        line: 0,
        body: body.to_owned(),
        sha: None,
        repo: repo.rsplit('/').next().map(str::to_owned),
        pr: Some(number),
    })
}

/// The review workspace of the PR, else one with a claim recorded on it.
fn workspace_of(state: &Value, repo: &str, number: u64) -> Option<String> {
    let all = Workspaces::of(state)
        .inspect_err(|error| crate::state_read::report(error))
        .ok()?;
    let name = repo.rsplit('/').next()?;
    let reviews = |found: Record<'_>| {
        found.fields().get("review").is_some_and(|review| {
            review.get("slug").and_then(Value::as_str) == Some(repo)
                && review.get("pr").and_then(Value::as_u64) == Some(number)
        })
    };
    let claims = |found: Record<'_>| {
        found
            .claim(name)
            .and_then(|claim| claim.map(Claim::pr).transpose())
            .inspect_err(|error| crate::state_read::report(error))
            .is_ok_and(|pr| pr.flatten() == Some(number))
    };

    all.records()
        .find(|(_, found)| reviews(*found))
        .or_else(|| all.records().find(|(_, found)| claims(*found)))
        .map(|(ws, _)| ws.to_owned())
}

/// Read before the submit, while the comments are still marked pending. A failed read keeps none.
pub(crate) fn pending_notes(
    run: Graphql<'_>,
    query: &str,
    variables: &Value,
    repo: &str,
    number: u64,
) -> Vec<Note> {
    match run(query, variables.clone()) {
        Ok(reply) => notes_of(&reply, repo, number),
        Err(error) => {
            tracing::warn!(%error, "the pending comments were not read, so no finding records them");
            Vec::new()
        }
    }
}

/// The review is sent by now, so a failure is only logged.
pub(crate) fn keep(repo: &str, number: u64, notes: &[Note]) {
    if notes.is_empty() {
        return;
    }
    let stored = ob_cmd::private::root().and_then(|root| {
        let meta = crate::files::meta_dir(&root);
        let ws =
            crate::state_read::reported(&meta).and_then(|state| workspace_of(&state, repo, number));

        record_notes(
            &meta,
            ws.as_deref().unwrap_or(NO_WORKSPACE),
            crate::view_run::now_ms(),
            notes,
        )
        .map_err(|error| error.to_string())
    });

    if let Err(error) = stored {
        tracing::warn!(%error, "the posted comments were not recorded as findings");
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[test]
    fn only_the_pending_comments_become_notes() {
        let reply = json!({ "data": { "repository": { "pullRequest": { "reviewThreads": { "nodes": [
            { "path": "a.rs", "line": 4, "comments": { "nodes": [
                { "state": "SUBMITTED", "body": "old" },
                { "state": "PENDING", "body": "mine", "originalCommit": { "oid": "abcdef1" } },
            ] } },
        ] } } } } });

        assert_eq!(
            notes_of(&reply, "o/app", 7),
            vec![Note {
                file: "a.rs".to_owned(),
                line: 4,
                body: "mine".to_owned(),
                sha: Some("abcdef1".to_owned()),
                repo: Some("app".to_owned()),
                pr: Some(7),
            }]
        );
    }

    #[rstest]
    #[case::review_first(7, Some("look"))]
    #[case::claimed(8, Some("work"))]
    #[case::nobody(9, None)]
    fn a_pr_belongs_to_its_review_workspace_then_to_its_claim(
        #[case] number: u64,
        #[case] want: Option<&str>,
    ) {
        let state = json!({ "workspaces": {
            "look": { "review": { "slug": "o/app", "pr": 7 } },
            "work": { "repos": { "app": { "pr": 8 } } },
        } });

        assert_eq!(workspace_of(&state, "o/app", number).as_deref(), want);
    }
}
