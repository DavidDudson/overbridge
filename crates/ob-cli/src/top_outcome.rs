//! The PR's part of the workspace's outcome record, from what a top refresh read. Best effort.

use std::path::Path;

use ob_fs::outcome::{self, Checks, PullRequest};
use serde_json::Value;

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)?
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn checks(value: &Value) -> Option<Checks> {
    let found = value.get("checks")?;
    let count = |key: &str| found.get(key).and_then(Value::as_u64).unwrap_or_default();

    Some(Checks {
        passed: count("passed"),
        pending: count("pending"),
        failing: found
            .get("failing")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|name| name.as_str().map(outcome::clipped))
            .collect(),
    })
}

/// The PR as `cache` shows it.
fn read(cache: &Value, repo: &str, number: u64) -> PullRequest {
    let row = cache
        .get("links")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find_map(|link| {
            let pr = link.get("pr")?;
            let same = pr.get("repo").and_then(Value::as_str) == Some(repo)
                && pr.get("number").and_then(Value::as_u64) == Some(number);

            same.then_some((link, pr))
        });

    PullRequest {
        number,
        url: row.and_then(|(link, _)| text(link, "url")),
        state: row.and_then(|(link, _)| text(link, "status")),
        review: row.and_then(|(_, pr)| text(pr, "decision")),
        checks: row.and_then(|(_, pr)| checks(pr)),
    }
}

/// Record each claimed PR, the merge of the ones `cache` says merged, and what it shows of the stack's other layers.
pub(crate) fn keep<'claim>(
    meta: &Path,
    ws: &str,
    claims: impl IntoIterator<Item = (&'claim str, u64)>,
    cache: &Value,
    at: u64,
) {
    for (repo, number) in claims {
        let merged = cache
            .get("merged")
            .and_then(|heads| heads.get(repo))
            .is_some();
        let mut found = read(cache, repo, number);

        if merged {
            found.state = Some("merged".to_owned());
        }
        drop(outcome::update(meta, ws, repo, at, |layer| {
            layer.pull_request(found);
        }));
    }
    drop(outcome::amend(meta, ws, at, |layer| {
        let Some(number) = layer.pr.as_ref().map(|pr| pr.number) else {
            return;
        };
        let found = read(cache, &layer.repo, number);

        if found.state.is_some() {
            layer.pull_request(found);
        }
    }));
}
