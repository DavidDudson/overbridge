//! The PR's part of the workspace's outcome record, from what a top refresh read. Best effort.

use std::collections::BTreeMap;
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
        // a row that shows none says so, so an earlier decision or failure does not stand
        review: row.map(|(_, pr)| text(pr, "decision").unwrap_or_default()),
        checks: row.map(|(_, pr)| checks(pr).unwrap_or_default()),
        title: row
            .and_then(|(_, pr)| text(pr, "title"))
            .map(|title| outcome::clipped(&title)),
        ..PullRequest::default()
    }
}

/// The PR of each branch in the local stacks of `repos`.
pub(crate) fn stacked<'claim>(
    root: &Path,
    repos: impl IntoIterator<Item = &'claim str>,
) -> BTreeMap<(String, String), u64> {
    repos
        .into_iter()
        .flat_map(|repo| {
            ob_stacks::display_stacks(root, repo)
                .unwrap_or_default()
                .into_iter()
                .flat_map(|stack| stack.layers)
                .filter_map(|layer| Some(((repo.to_owned(), layer.branch), layer.pr?)))
        })
        .collect()
}

/// Record each claimed PR, the merge of the ones `cache` says merged, and what it shows of the stack's other layers.
pub(crate) fn keep<'claim>(
    meta: &Path,
    ws: &str,
    claims: impl IntoIterator<Item = (&'claim str, u64)>,
    (cache, stacked): (&Value, &BTreeMap<(String, String), u64>),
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
        let number = layer.pr.as_ref().map(|pr| pr.number).or_else(|| {
            stacked
                .get(&(layer.repo.clone(), layer.branch.clone()))
                .copied()
        });
        let Some(number) = number else {
            return;
        };
        let found = read(cache, &layer.repo, number);

        if found.state.is_some() || layer.pr.is_none() {
            layer.pull_request(found);
        }
    }));
}

#[cfg(test)]
mod tests {
    use ob_fs::outcome::{self, Checks};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::{BTreeMap, keep};

    #[test]
    fn a_stack_layer_gets_its_pr_and_a_quiet_row_clears_an_old_failure() {
        let meta = tempfile::tempdir().unwrap();
        let stacked = BTreeMap::from([(("app".to_owned(), "low".to_owned()), 3)]);
        let row = |facts| json!({"links": [{"url": "u", "status": "open", "pr": facts}]});
        let failing = row(
            json!({"repo": "app", "number": 3, "decision": "CHANGES_REQUESTED",
            "checks": {"passed": 0, "pending": 0, "failing": ["ci"]}}),
        );
        let quiet = row(json!({"repo": "app", "number": 3}));
        outcome::update_branch(meta.path(), "w", ("app", "low"), 1, |layer| {
            layer.review.get_or_insert_default();
        })
        .unwrap();

        keep(meta.path(), "w", [], (&failing, &stacked), 2);
        keep(meta.path(), "w", [], (&quiet, &stacked), 3);

        let pr = outcome::read(meta.path(), "w").unwrap().unwrap().layers["app@low"]
            .pr
            .clone()
            .unwrap();
        assert_eq!(
            (pr.number, pr.review, pr.checks),
            (3, Some(String::new()), Some(Checks::default()))
        );
    }
}
