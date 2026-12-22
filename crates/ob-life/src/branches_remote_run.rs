//! The real forge and git behind `branches_remote::prune_remote`: one paged GraphQL read of every branch with the PRs naming it, a batched re-read before
//! each delete batch, and a lease-pinned `git push --delete` (never forced).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde_json::Value;

use crate::branches::RepoGit as _;
use crate::branches_remote::{RemoteBranch, RemoteGit, RemotePr};
use crate::branches_run::Real;
use crate::cleanup_rounds::ReadError;
use crate::cleanup_scan::PrState;

/// How long the pass waits between two delete batches, to spare the API's rate limit.
const PAUSE: Duration = Duration::from_secs(2);

const PR_FIELDS: &str = "associatedPullRequests(first: 10) { pageInfo { hasNextPage } nodes { state headRefName headRefOid mergedAt } }";

const LIST: &str = "query($owner: String!, $name: String!, $after: String) { repository(owner: $owner, name: $name) { \
    branchProtectionRules(first: 100) { nodes { pattern } } \
    refs(refPrefix: \"refs/heads/\", first: 100, after: $after) { pageInfo { hasNextPage endCursor } \
    nodes { name target { oid } PR_FIELDS } } } }";

/// The date and time of `2026-12-22T10:04:20Z` as (year, month, day, hour, minute, second), when they are in range (year 1970 to 9999).
fn fields(text: &str) -> Option<[u64; 6]> {
    let (date, time) = text.trim_end_matches('Z').split_once('T')?;
    let part = |text: &str| text.parse::<u64>().ok();
    let mut day = date.split('-').map(part);
    let mut clock = time.split([':', '.']).map(part);
    let found = [
        day.next()??,
        day.next()??,
        day.next()??,
        clock.next()??,
        clock.next()??,
        clock.next()??,
    ];
    let [year, month, of, hour, minute, second] = found;

    ((1970..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&of)
        && hour <= 23
        && minute <= 59
        && second <= 60)
        .then_some(found)
}

/// `2026-12-22T10:04:20Z` as epoch milliseconds; `None` for anything else.
#[expect(
    clippy::arithmetic_side_effects,
    reason = "every part is range-checked by `fields`, so the civil-date arithmetic cannot overflow"
)]
pub(crate) fn iso_ms(text: &str) -> Option<u64> {
    let [year, month, of, hour, minute, second] = fields(text)?;
    let year = if month <= 2 { year - 1 } else { year };
    let era = year / 400;
    let yoe = year - era * 400;
    let shifted = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * shifted + 2) / 5 + of - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = (era * 146_097 + doe).checked_sub(719_468)?;

    Some(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000)
}

fn branch_of(node: &Value) -> Option<RemoteBranch> {
    let name = node.get("name")?.as_str()?;
    let prs = node
        .pointer("/associatedPullRequests/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|pr| pr.get("headRefName").and_then(Value::as_str) == Some(name))
        .filter_map(|pr| {
            let state = match pr.get("state")?.as_str()? {
                "OPEN" => PrState::Open,
                "MERGED" => PrState::Merged,
                "CLOSED" => PrState::Closed,
                _ => return None,
            };

            Some(RemotePr {
                state,
                oid: pr.get("headRefOid")?.as_str()?.to_owned(),
                merged_ms: pr.get("mergedAt").and_then(Value::as_str).and_then(iso_ms),
            })
        })
        .collect();

    Some(RemoteBranch {
        name: name.to_owned(),
        tip: node.pointer("/target/oid")?.as_str()?.to_owned(),
        prs,
        more_prs: node
            .pointer("/associatedPullRequests/pageInfo/hasNextPage")
            .and_then(Value::as_bool)
            != Some(false),
    })
}

/// A repo's remote, read through `gh` and deleted through its bare clone.
pub(crate) struct RealRemote<'real> {
    pub(crate) local: &'real Real<'real>,
}

impl RealRemote<'_> {
    fn graphql(&self, query: &str, after: Option<&str>) -> Result<Value, ReadError> {
        let bare = ob_git::bare_path(self.local.root, &self.local.spec.name);
        let query_arg = format!("query={query}");
        let mut cmd = vec![
            "gh",
            "api",
            "graphql",
            "-f",
            &query_arg,
            "-F",
            "owner={owner}",
            "-F",
            "name={repo}",
        ];
        let after_arg = after.map(|cursor| format!("after={cursor}"));

        if let Some(cursor) = &after_arg {
            cmd.extend(["-f", cursor]);
        }
        let ran = self.local.run.run(&cmd, &bare);

        if !ran.ok {
            return Err(ReadError::new(format!(
                "gh api graphql failed: {}",
                ran.stderr.lines().next().unwrap_or_default()
            )));
        }
        let body: Value = serde_json::from_str(&ran.stdout)
            .map_err(|fault| ReadError::new(format!("unreadable GraphQL reply: {fault}")))?;

        if let Some(first) = body.get("errors").and_then(Value::as_array) {
            return Err(ReadError::new(format!("GraphQL said {first:?}")));
        }

        body.pointer("/data/repository")
            .cloned()
            .ok_or_else(|| ReadError::new("GraphQL named no repository"))
    }

    fn read_all(&self) -> Result<(Vec<RemoteBranch>, Vec<String>), ReadError> {
        let query = LIST.replace("PR_FIELDS", PR_FIELDS);
        let mut after: Option<String> = None;
        let (mut branches, mut patterns) = (Vec::new(), Vec::new());
        let all = |repo: &Value, path: &str| -> Vec<Value> {
            repo.pointer(path)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };

        loop {
            let repo = self.graphql(&query, after.as_deref())?;

            patterns.extend(
                all(&repo, "/branchProtectionRules/nodes")
                    .iter()
                    .filter_map(|rule| rule.get("pattern")?.as_str().map(str::to_owned)),
            );
            branches.extend(all(&repo, "/refs/nodes").iter().filter_map(branch_of));

            let more = repo.pointer("/refs/pageInfo");
            let next = more.and_then(|page| page.get("endCursor")?.as_str());

            match (
                more.and_then(|page| page.get("hasNextPage")?.as_bool()),
                next,
            ) {
                (Some(true), Some(cursor)) => after = Some(cursor.to_owned()),
                _ => break,
            }
        }

        Ok((branches, patterns))
    }
}

impl RemoteGit for RealRemote<'_> {
    fn branches(&self) -> Result<(Vec<RemoteBranch>, Vec<String>), ReadError> {
        self.read_all()
    }

    fn held(&self) -> Result<HashSet<String>, ReadError> {
        self.local.protected()
    }

    fn reread(&self, names: &[String]) -> Result<HashMap<String, RemoteBranch>, ReadError> {
        let aliases = names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let full = Value::String(format!("refs/heads/{name}"));

                [
                    "b",
                    &index.to_string(),
                    ": ref(qualifiedName: ",
                    &full.to_string(),
                    ") { name target { oid } ",
                    PR_FIELDS,
                    " } ",
                ]
                .concat()
            })
            .collect::<Vec<String>>()
            .concat();
        let query = format!(
            "query($owner: String!, $name: String!) {{ repository(owner: $owner, name: $name) {{ {aliases} }} }}"
        );
        let repo = self.graphql(&query, None)?;

        Ok((0..names.len())
            .filter_map(|index| branch_of(repo.get(format!("b{index}"))?))
            .map(|branch| (branch.name.clone(), branch))
            .collect())
    }

    fn delete(&self, branch: &RemoteBranch) -> Result<(), ReadError> {
        let lease = format!(
            "--force-with-lease=refs/heads/{}:{}",
            branch.name, branch.tip
        );
        let gone = format!(":refs/heads/{}", branch.name);

        ob_git::bare_git(
            self.local.root,
            &self.local.spec.name,
            &["push", "origin", &lease, &gone],
            self.local.limits.git,
        )
        .map(drop)
        .map_err(|fault| ReadError::new(fault.to_string()))
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the pause spaces out live API calls of a manual command; there is no clock or event to wait on"
    )]
    fn pause(&self) {
        std::thread::sleep(PAUSE);
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn iso_times_read_as_epoch_milliseconds() {
        assert_eq!(
            (
                iso_ms("1970-01-02T00:00:00Z"),
                iso_ms("2026-12-22T10:04:20Z"),
                iso_ms("2026-13-22T10:04:20Z"),
                iso_ms("nope")
            ),
            (Some(86_400_000), Some(1_797_933_860_000), None, None)
        );
    }

    #[test]
    fn a_pr_of_another_head_does_not_count() {
        let node = serde_json::json!({
            "name": "feat/a", "target": { "oid": "c1" },
            "associatedPullRequests": { "pageInfo": { "hasNextPage": false }, "nodes": [
                { "state": "MERGED", "headRefName": "feat/a", "headRefOid": "c1", "mergedAt": "1970-01-02T00:00:00Z" },
                { "state": "OPEN", "headRefName": "other", "headRefOid": "c1", "mergedAt": null }
            ] }
        });

        assert_eq!(
            branch_of(&node),
            Some(RemoteBranch {
                name: "feat/a".to_owned(),
                tip: "c1".to_owned(),
                prs: vec![RemotePr {
                    state: PrState::Merged,
                    oid: "c1".to_owned(),
                    merged_ms: Some(86_400_000)
                }],
                more_prs: false,
            })
        );
    }
}
