//! The workspace's repos, PRs and work items as span attributes.

use serde_json::Value;

use super::At;
use crate::num::js_str;
use crate::prs;

pub(super) fn field<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key).and_then(Value::as_str)
}

pub(super) fn list<'a>(val: &'a Value, key: &str) -> &'a [Value] {
    val.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

pub(super) fn number(val: &Value, key: &str) -> Option<f64> {
    val.get(key).and_then(Value::as_f64)
}

/// The attributes that tie a workspace to its repos, branches, PRs and work items. Arrays line up: entry n of each `overbridge.pr.*` is the same PR.
/// The repo a row names: its slug, else its bare name.
pub(super) fn repo_name(row: &Value) -> String {
    field(row, "slug")
        .or_else(|| field(row, "repo"))
        .unwrap_or_default()
        .to_owned()
}

/// The repo, repo-name and branch attributes: one entry per repo.
pub(super) fn repo_attributes(left: &mut At, repos: &[Value]) {
    left.strs(
        "overbridge.repo",
        &repos.iter().map(repo_name).collect::<Vec<_>>(),
    );
    left.strs(
        "overbridge.repo.name",
        &repos
            .iter()
            .map(|row| field(row, "repo").unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
    );
    left.strs(
        "overbridge.branch",
        &repos
            .iter()
            .filter_map(|row| {
                field(row, "branch")
                    .filter(|second| !second.is_empty())
                    .map(str::to_owned)
            })
            .collect::<Vec<_>>(),
    );
}

/// The attributes of every PR of the workspace, one array entry per PR.
pub(super) fn pr_attributes(left: &mut At, prs: &[(&Value, &Value)]) {
    let of_prs = |pick: &dyn Fn(&Value) -> String| -> Vec<String> {
        prs.iter().map(|(_, point)| pick(point)).collect()
    };
    left.ints(
        "overbridge.pr.number",
        &prs.iter()
            .map(|(_, point)| number(point, "number").unwrap_or(f64::NAN))
            .collect::<Vec<_>>(),
    );
    left.strs(
        "overbridge.pr.repo",
        &prs.iter()
            .map(|(row, _)| repo_name(row))
            .collect::<Vec<_>>(),
    );
    left.strs(
        "overbridge.pr.url",
        &of_prs(&|point| field(point, "url").unwrap_or_default().to_owned()),
    );
    left.strs(
        "overbridge.pr.state",
        &of_prs(&|point| field(point, "state").unwrap_or("unknown").to_owned()),
    );
    left.strs(
        "overbridge.pr.merged_at",
        &of_prs(&|point| field(point, "mergedAt").unwrap_or_default().to_owned()),
    );
    left.strs(
        "overbridge.pr.stack_layer",
        &of_prs(&|point| match point.get("layer") {
            Some(length) if length.is_object() => format!(
                "{}/{}",
                js_str(number(length, "n").unwrap_or(f64::NAN)),
                js_str(number(length, "of").unwrap_or(f64::NAN))
            ),
            _ => String::new(),
        }),
    );
    left.flags(
        "overbridge.pr.claimed",
        &prs.iter()
            .map(|(row, point)| {
                number(row, "claimedPr").is_some_and(|ch| number(point, "number") == Some(ch))
            })
            .collect::<Vec<_>>(),
    );
}

/// The work item attributes and the whole link table as JSON.
pub(super) fn item_attributes(left: &mut At, links: &Value, items: &[Value]) {
    left.strs(
        "overbridge.item.id",
        &items
            .iter()
            .map(|idx| field(idx, "id").unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
    );
    left.strs(
        "overbridge.item.provider",
        &items
            .iter()
            .map(|idx| field(idx, "provider").unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
    );
    left.strs(
        "overbridge.item.title",
        &items
            .iter()
            .map(|idx| field(idx, "title").unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
    );
    left.str(
        "overbridge.links.json",
        serde_json::to_string(links).ok().as_deref(),
    );
}

pub(super) fn link_attributes(links: Option<&Value>, rows: &[Value]) -> At {
    let mut left = At::default();
    let Some(links) = links else {
        return left;
    };
    let repos = list(links, "repos");
    let prs: Vec<(&Value, &Value)> = repos
        .iter()
        .flat_map(|row| list(row, "prs").iter().map(move |point| (row, point)))
        .collect();
    let items = list(links, "items");
    let of_prs = |pick: &dyn Fn(&Value) -> String| -> Vec<String> {
        prs.iter().map(|(_, point)| pick(point)).collect()
    };
    let times = |left: &mut At, key: &str, field_name: &str| {
        if !rows.is_empty() {
            left.strs(
                key,
                &of_prs(&|point| field(point, field_name).unwrap_or_default().to_owned()),
            );
        }
    };
    let named = |left: &mut At, key: &str, pick: &str| {
        if !rows.is_empty() {
            let val: Vec<f64> = (0..prs.len())
                .map(|idx| {
                    rows.get(idx)
                        .and_then(|row| number(row, pick))
                        .unwrap_or(-1.0)
                })
                .collect();
            left.ints(key, &val);
        }
    };

    repo_attributes(&mut left, repos);
    pr_attributes(&mut left, &prs);
    item_attributes(&mut left, links, items);
    times(&mut left, "overbridge.pr.created_at", "createdAt");
    times(&mut left, "overbridge.pr.ready_at", "readyAt");
    times(&mut left, "overbridge.pr.first_green_at", "firstGreenAt");
    times(&mut left, "overbridge.pr.first_review_at", "firstReviewAt");
    times(&mut left, "overbridge.pr.approved_at", "approvedAt");
    times(&mut left, "overbridge.pr.first_commit_at", "firstCommitAt");
    for (key, pick) in [
        ("overbridge.pr.open_to_green_ms", "openToGreenMs"),
        ("overbridge.pr.green_to_merge_ms", "greenToMergeMs"),
        ("overbridge.pr.open_to_merge_ms", "openToMergeMs"),
        ("overbridge.pr.review_wait_ms", "reviewWaitMs"),
        ("overbridge.pr.review_resolve_ms", "reviewResolveMs"),
        ("overbridge.pr.turns", "turns"),
        ("overbridge.pr.check_reruns", "checkReruns"),
        ("overbridge.pr.commits_after_open", "commitsAfterOpen"),
    ] {
        named(&mut left, key, pick);
    }
    if !rows.is_empty() {
        let costs: Vec<String> = (0..prs.len())
            .map(|idx| {
                rows.get(idx)
                    .and_then(|row| number(row, "costUsd"))
                    .map_or_else(String::new, js_str)
            })
            .collect();
        left.strs("overbridge.pr.cost_usd", &costs);
    }
    if let Some(ch) = prs::cycle(links) {
        let strs_of = |key_x: &str| -> Option<String> {
            ch.get(key_x).and_then(Value::as_str).map(str::to_owned)
        };
        let ids: Vec<String> =
            ch.get("items")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |length| {
                    length
                        .iter()
                        .filter_map(|val| val.as_str().map(str::to_owned))
                        .collect()
                });
        left.strs("overbridge.cycle.item.id", &ids);
        left.str(
            "overbridge.cycle.created_at",
            strs_of("createdAt").as_deref(),
        );
        left.str(
            "overbridge.cycle.first_commit_at",
            strs_of("firstCommitAt").as_deref(),
        );
        left.str(
            "overbridge.cycle.pr_opened_at",
            strs_of("prOpenedAt").as_deref(),
        );
        left.str("overbridge.cycle.merged_at", strs_of("mergedAt").as_deref());
        let ms = |key_x: &str| ch.get(key_x).and_then(Value::as_f64);
        left.int("overbridge.cycle.to_first_commit_ms", ms("toFirstCommitMs"));
        left.int("overbridge.cycle.to_pr_ms", ms("toPrMs"));
        left.int("overbridge.cycle.to_merge_ms", ms("toMergeMs"));
        left.int("overbridge.cycle.total_ms", ms("totalMs"));
    }
    left
}
