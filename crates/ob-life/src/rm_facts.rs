//! The facts of an ending that the removal reads before it deletes their sources. A source that cannot be read
//! leaves its facts unrecorded.

use std::collections::BTreeMap;

use ob_cli::Env;
use ob_fs::outcome::{self, Cost, PullRequest};
use ob_ids::GithubRepo;
use serde_json::Value;

use crate::Ctx;
use crate::add::get_repo;
use crate::light_read;
use crate::rm_cache::Record;

/// The history totals of `ws` and the last reading of its context window.
pub(crate) fn cost(env: &Env, ws: &str) -> Option<Cost> {
    let meta = env.meta();
    let records = ob_history::store::read_records(&meta.join("history"), ws, 0.0);
    let totals = ob_history::totals(&records);
    let context_pct = std::fs::read_to_string(meta.join("context").join(format!("{ws}.json")))
        .ok()
        .and_then(|held| serde_json::from_str::<Value>(&held).ok())
        .and_then(|reading| reading.get("pct")?.as_f64())
        .and_then(|pct| format!("{:.0}", pct.clamp(0.0, 100.0)).parse().ok());

    (totals.is_some() || context_pct.is_some()).then(|| Cost {
        agent_ms: totals.map(|found| found.agent_ms),
        waiting_ms: totals.map(|found| found.waiting_ms),
        tool_calls: totals.map(|found| found.tool_calls),
        context_pct,
    })
}

/// The PR `number` as one row of a light read holds it.
fn pull_request(row: &Value, number: u64) -> Option<PullRequest> {
    let text = |pointer: &str| {
        row.pointer(pointer)
            .and_then(Value::as_str)
            .map(outcome::clipped)
    };
    let count = |key: &str| row.get(key).and_then(Value::as_u64);
    let state = match row.get("state").and_then(Value::as_str)? {
        "MERGED" => Some("merged"),
        "CLOSED" => Some("closed"),
        _ => None,
    };
    let by = match state {
        Some("merged") => text("/mergedBy/login"),
        Some(_) => text("/timelineItems/nodes/0/actor/login"),
        None => None,
    };

    Some(PullRequest {
        number,
        state: state.map(str::to_owned),
        url: text("/url"),
        title: text("/title"),
        by,
        additions: count("additions"),
        deletions: count("deletions"),
        ..PullRequest::default()
    })
}

/// Each branch of `ws` with a PR, by repo: from its claims and from its outcome record.
fn prs(env: &Env, ws: &str, record: &Record) -> BTreeMap<String, BTreeMap<u64, String>> {
    let layers = outcome::read(&env.meta(), ws)
        .ok()
        .flatten()
        .unwrap_or_default()
        .layers;
    let recorded = layers.into_values().filter_map(|layer| {
        let number = layer.pr?.number;

        Some((layer.repo, number, layer.branch))
    });
    let claimed = record
        .get("repos")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(repo, claim)| {
            let number = claim.get("pr")?.as_u64()?;
            let branch = claim
                .get("branch")
                .and_then(Value::as_str)
                .unwrap_or_default();

            Some((repo.clone(), number, branch.to_owned()))
        });

    recorded
        .chain(claimed)
        .fold(BTreeMap::new(), |mut found, (repo, number, branch)| {
            found.entry(repo).or_default().insert(number, branch);
            found
        })
}

/// Record the title, size and merger or closer of every PR of `ws`. Best effort.
pub(crate) fn keep_prs(ctx: &Ctx<'_>, ws: &str, record: &Record, at: u64) {
    for (repo, numbers) in prs(ctx.env, ws, record) {
        let Some(slug) = get_repo(ctx, &repo)
            .ok()
            .and_then(|spec| spec.url.parse::<GithubRepo>().ok())
        else {
            continue;
        };
        let asked: Vec<u64> = numbers.keys().copied().collect();
        let Ok(found) = light_read::read(ctx, &slug.to_string(), (&asked, &[]), true) else {
            continue;
        };
        for (number, branch) in numbers {
            let Some(next) = found
                .get(format!("i{number}"))
                .and_then(|row| pull_request(row, number))
            else {
                continue;
            };
            drop(outcome::update_branch(
                &ctx.env.meta(),
                ws,
                (&repo, &branch),
                at,
                |layer| layer.pull_request(next),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::merged("MERGED", Some("merged"), Some("ann"))]
    #[case::closed("CLOSED", Some("closed"), Some("bo"))]
    #[case::open("OPEN", None, None)]
    fn a_row_says_who_ended_the_pr(
        #[case] state: &str,
        #[case] want: Option<&str>,
        #[case] by: Option<&str>,
    ) {
        let row = json!({
            "state": state, "title": "Retry", "url": "https://github.com/o/r/pull/4", "additions": 86, "deletions": 23,
            "mergedBy": { "login": "ann" },
            "timelineItems": { "nodes": [{ "actor": { "login": "bo" } }] },
        });

        assert_eq!(
            pull_request(&row, 4),
            Some(PullRequest {
                number: 4,
                state: want.map(str::to_owned),
                url: Some("https://github.com/o/r/pull/4".to_owned()),
                title: Some("Retry".to_owned()),
                by: by.map(str::to_owned),
                additions: Some(86),
                deletions: Some(23),
                ..PullRequest::default()
            })
        );
    }
}
