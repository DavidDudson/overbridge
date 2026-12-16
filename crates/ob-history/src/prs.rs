//! PR rows and cycles (`src/pr-stats.ts`).
//!
//! The links snapshot (`WorkspaceLinks`) is read as JSON. Its times are ISO strings read the way `Date.parse` reads the form
//! `toISOString` writes; any other form counts as unknown.

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::num::num;
use crate::prices::Prices;
use crate::record::{Linked, Record};
use crate::stages;
use crate::time::parse_iso;

/// The string at `key` of a JSON object.
fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// `Date.parse` of an optional ISO string, none when unknown.
fn ms(iso: Option<&str>) -> Option<f64> {
    iso.and_then(parse_iso)
}

/// `to - from` in ms, or none when either is unknown or `to` is before `from`.
fn between(from: Option<&str>, to: Option<&str>) -> Option<f64> {
    let (a, b) = (ms(from)?, ms(to)?);
    (b >= a).then_some(b - a)
}

/// The items of a JSON array field, none when it is not an array.
fn items<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// One PR of a workspace's links with the repo it is in.
struct Cand<'a> {
    repo: &'a Value,
    pr: &'a Value,
    /// `owner/name`, or the overbridge repo name when it has no GitHub remote.
    name: &'a str,
    created: Option<f64>,
}

impl Cand<'_> {
    fn claimed(&self) -> bool {
        match (self.repo.get("claimedPr"), self.pr.get("number")) {
            (Some(Value::Number(c)), Some(Value::Number(n))) => c.as_f64() == n.as_f64(),
            _ => false,
        }
    }
}

/// The PR a thing at `at` belongs to among `idx` (indexes into `cands`): the last opened by then, else the first; with unknown open
/// times, the claimed PR (else the last).
fn owner(cands: &[Cand<'_>], idx: &[usize], at: f64) -> Option<usize> {
    if idx.len() <= 1 {
        return idx.first().copied();
    }
    let mut dated: Vec<(usize, f64)> = Vec::with_capacity(idx.len());
    for &i in idx {
        match cands.get(i).and_then(|c| c.created) {
            Some(t) => dated.push((i, t)),
            None => {
                return idx
                    .iter()
                    .copied()
                    .find(|&j| cands.get(j).is_some_and(Cand::claimed))
                    .or_else(|| idx.last().copied());
            }
        }
    }
    dated.sort_by(|a, b| a.1.total_cmp(&b.1));
    dated
        .iter()
        .rev()
        .find(|d| d.1 <= at)
        .or_else(|| dated.first())
        .map(|d| d.0)
}

/// Runs of a check command that came after a failed run of the same command in the same repo: when, and the repo.
fn check_reruns<'a>(records: &[&'a Record]) -> Vec<(f64, &'a str)> {
    let mut runs: Vec<_> = records
        .iter()
        .filter_map(|r| match r {
            Record::Check(c) => Some(c),
            _ => None,
        })
        .collect();
    runs.sort_by(|a, b| a.at.total_cmp(&b.at));
    let mut failed: HashMap<(&str, &str), bool> = HashMap::new();
    let mut out = Vec::new();
    for r in runs {
        // a stop from the check queue view is neither a rerun nor a pass or failure: what came before still stands
        if r.killed == Some(true) {
            continue;
        }
        let key = (r.repo.as_str(), r.command.as_str());
        if failed.get(&key) == Some(&true) {
            out.push((r.at, r.repo.as_str()));
        }
        failed.insert(key, r.exit != 0.0);
    }
    out
}

/// What the history adds to one PR row.
#[derive(Default)]
struct Acc {
    turns: f64,
    unpriced: f64,
    reruns: f64,
    cost: Option<f64>,
}

/// One workspace's PR rows (`prRows`) and whether each is in the window: the agent worked on it, or it opened or merged then.
fn ws_rows(
    ws: &str,
    records: &[&Record],
    links: &Value,
    prices: Option<&Prices>,
    since: Option<f64>,
    out: &mut Vec<Value>,
) {
    let mut cands: Vec<Cand<'_>> = Vec::new();
    for repo in items(links, "repos") {
        for pr in items(repo, "prs") {
            cands.push(Cand {
                repo,
                pr,
                name: str_of(repo, "slug")
                    .or_else(|| str_of(repo, "repo"))
                    .unwrap_or_default(),
                created: ms(str_of(pr, "createdAt")),
            });
        }
    }
    if cands.is_empty() {
        return;
    }
    let all: Vec<usize> = (0..cands.len()).collect();
    let mut accs: Vec<Acc> = cands.iter().map(|_| Acc::default()).collect();

    let (turns, _) = stages::fold(records, prices);
    for t in &turns {
        let Some(acc) = owner(&cands, &all, t.start).and_then(|i| accs.get_mut(i)) else {
            continue;
        };
        acc.turns += 1.0;
        if let Some(cost) = t.cost_usd {
            acc.cost = Some(acc.cost.unwrap_or(0.0) + cost);
        } else if t.usage.is_some() {
            acc.unpriced += 1.0;
        }
    }
    for (at, repo) in check_reruns(records) {
        let mine: Vec<usize> = cands
            .iter()
            .enumerate()
            .filter(|(_, c)| c.name == repo || str_of(c.repo, "repo") == Some(repo))
            .map(|(i, _)| i)
            .collect();
        if let Some(acc) = owner(&cands, &mine, at).and_then(|i| accs.get_mut(i)) {
            acc.reruns += 1.0;
        }
    }

    let item = items(links, "items")
        .first()
        .and_then(|i| str_of(i, "id"))
        .filter(|i| !i.is_empty());
    for (c, acc) in cands.iter().zip(&accs) {
        let touched = since.is_none_or(|since| {
            acc.turns > 0.0
                || acc.reruns > 0.0
                || ["createdAt", "mergedAt"]
                    .iter()
                    .any(|k| ms(str_of(c.pr, k)).is_some_and(|t| t >= since))
        });
        if !touched {
            continue;
        }
        out.push(Value::Object(row(ws, c, acc, item)));
    }
}

/// One PR row, its keys in the order the TypeScript builds them.
fn row(ws: &str, c: &Cand<'_>, acc: &Acc, item: Option<&str>) -> Map<String, Value> {
    let p = c.pr;
    let mut m = Map::new();
    m.insert("ws".to_owned(), Value::String(ws.to_owned()));
    m.insert("repo".to_owned(), Value::String(c.name.to_owned()));
    m.insert(
        "number".to_owned(),
        p.get("number").cloned().unwrap_or(Value::Null),
    );
    m.insert(
        "state".to_owned(),
        p.get("state")
            .filter(|s| !s.is_null())
            .cloned()
            .unwrap_or_else(|| Value::String("unknown".to_owned())),
    );
    m.insert("turns".to_owned(), num(acc.turns));
    m.insert("unpricedTurns".to_owned(), num(acc.unpriced));
    m.insert("checkReruns".to_owned(), num(acc.reruns));
    if let Some(item) = item {
        m.insert("item".to_owned(), Value::String(item.to_owned()));
    }
    for k in [
        "url",
        "commits",
        "commitsAfterOpen",
        "createdAt",
        "readyAt",
        "firstGreenAt",
        "firstReviewAt",
        "approvedAt",
        "mergedAt",
    ] {
        if let Some(v) = p.get(k).filter(|v| !v.is_null()) {
            m.insert(k.to_owned(), v.clone());
        }
    }
    let at = |k: &str| str_of(p, k);
    for (key, from, to) in [
        ("openToGreenMs", "createdAt", "firstGreenAt"),
        ("greenToMergeMs", "firstGreenAt", "mergedAt"),
        ("openToMergeMs", "createdAt", "mergedAt"),
        ("reviewWaitMs", "readyAt", "firstReviewAt"),
        ("reviewResolveMs", "firstReviewAt", "approvedAt"),
    ] {
        if let Some(d) = between(at(from), at(to)) {
            m.insert(key.to_owned(), num(d));
        }
    }
    if let Some(cost) = acc.cost {
        m.insert("costUsd".to_owned(), num(cost));
    }
    m
}

/// One workspace's `prRows`, every PR in the order of its links.
pub(crate) fn pr_rows(
    ws: &str,
    records: &[&Record],
    links: &Value,
    prices: Option<&Prices>,
) -> Vec<Value> {
    let mut out = Vec::new();
    ws_rows(ws, records, links, prices, None, &mut out);
    out
}

/// `cycleRow` of one workspace's links.
pub(crate) fn cycle(links: &Value) -> Option<Map<String, Value>> {
    cycle_row(links).map(|(m, _)| m)
}

/// `prRows` of every workspace, kept when the PR was touched in the window (`since`; 0 is all time), as a JSON array.
#[must_use]
pub fn rows(linked: &[Linked<'_>], prices: Option<&Prices>, since: f64) -> Value {
    let mut out = Vec::new();
    for l in linked {
        if let Some(links) = l.links {
            ws_rows(l.ws, l.records, links, prices, Some(since), &mut out);
        }
    }
    Value::Array(out)
}

/// `prRows` of every workspace with no window filter: what `overbridge history --by prs` starts from.
#[must_use]
pub fn rows_all(linked: &[Linked<'_>], prices: Option<&Prices>) -> Value {
    let mut out = Vec::new();
    for l in linked {
        if let Some(links) = l.links {
            ws_rows(l.ws, l.records, links, prices, None, &mut out);
        }
    }
    Value::Array(out)
}

/// The earliest of the times that parse, as the string it was written in.
fn earliest<'a>(times: impl Iterator<Item = Option<&'a str>>) -> Option<&'a str> {
    let mut best: Option<(&str, f64)> = None;
    for t in times.flatten() {
        if let Some(m) = parse_iso(t)
            && best.is_none_or(|b| m < b.1)
        {
            best = Some((t, m));
        }
    }
    best.map(|b| b.0)
}

/// The workspace's cycle (`cycleRow`): created, first commit, PR opened, merged, with when it merged. None without links or any PR.
fn cycle_row(links: &Value) -> Option<(Map<String, Value>, Option<f64>)> {
    let prs: Vec<&Value> = items(links, "repos")
        .iter()
        .flat_map(|r| items(r, "prs"))
        .filter(|p| str_of(p, "state") != Some("closed"))
        .collect();
    if prs.is_empty() {
        return None;
    }
    let mut m = Map::new();
    m.insert(
        "ws".to_owned(),
        links.get("ws").cloned().unwrap_or(Value::Null),
    );
    m.insert(
        "items".to_owned(),
        Value::Array(
            items(links, "items")
                .iter()
                .map(|i| i.get("id").cloned().unwrap_or(Value::Null))
                .collect(),
        ),
    );
    let created = str_of(links, "created");
    let first_commit = earliest(prs.iter().map(|p| str_of(p, "firstCommitAt")));
    let opened = earliest(prs.iter().map(|p| str_of(p, "createdAt")));
    let all_merged = prs
        .iter()
        .all(|p| str_of(p, "state") == Some("merged") && ms(str_of(p, "mergedAt")).is_some());
    let merged = if all_merged {
        let mut best: Option<(&str, f64)> = None;
        for t in prs.iter().filter_map(|p| str_of(p, "mergedAt")) {
            if let Some(v) = parse_iso(t)
                && best.is_none_or(|b| v > b.1)
            {
                best = Some((t, v));
            }
        }
        best.map(|b| b.0)
    } else {
        None
    };
    for (key, value) in [
        ("createdAt", created),
        ("firstCommitAt", first_commit),
        ("prOpenedAt", opened),
        ("mergedAt", merged),
    ] {
        if let Some(v) = value.filter(|v| !v.is_empty()) {
            m.insert(key.to_owned(), Value::String(v.to_owned()));
        }
    }
    for (key, from, to) in [
        ("toFirstCommitMs", created, first_commit),
        ("toPrMs", first_commit.or(created), opened),
        ("toMergeMs", opened, merged),
        ("totalMs", created, merged),
    ] {
        if let Some(d) = between(from, to) {
            m.insert(key.to_owned(), num(d));
        }
    }
    Some((m, ms(merged)))
}

/// `cycleRow` of every workspace's links, kept when merged in the window, as a JSON array.
#[must_use]
pub fn cycles(linked: &[Linked<'_>], since: f64) -> Value {
    Value::Array(
        linked
            .iter()
            .filter_map(|l| cycle_row(l.links?))
            .filter(|(_, merged)| since == 0.0 || merged.is_some_and(|t| t >= since))
            .map(|(m, _)| Value::Object(m))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mk_cand<'a>(repo: &'a Value, pr: &'a Value, created: Option<f64>) -> Cand<'a> {
        Cand {
            repo,
            pr,
            name: "r",
            created,
        }
    }

    fn cycle(links: &Value) -> String {
        cycle_row(links).map_or_else(String::new, |(m, _)| Value::Object(m).to_string())
    }

    #[test]
    fn a_closed_pr_is_no_cycle_and_an_open_one_has_no_merge() {
        let closed = json!({"ws":"a","items":[],"repos":[{"repo":"r","prs":[{"number":1,"state":"closed"}]}]});
        assert_eq!(cycle(&closed), "");
        let open = json!({"ws":"a","created":"2025-10-01T00:00:00.000Z","items":[{"id":"#1"}],"repos":[{"repo":"r","prs":[
            {"number":1,"state":"merged","createdAt":"2025-10-02T00:00:00.000Z","mergedAt":"2025-10-03T00:00:00.000Z","firstCommitAt":"2025-10-01T12:00:00.000Z"},
            {"number":2,"state":"open","createdAt":"2025-10-02T06:00:00.000Z"}]}]});
        assert_eq!(
            cycle(&open),
            r##"{"ws":"a","items":["#1"],"createdAt":"2025-10-01T00:00:00.000Z","firstCommitAt":"2025-10-01T12:00:00.000Z","prOpenedAt":"2025-10-02T00:00:00.000Z","toFirstCommitMs":43200000,"toPrMs":43200000}"##
        );
    }

    #[test]
    fn the_last_merge_ends_a_cycle_of_several_prs() {
        let l = json!({"ws":"a","created":"2025-10-01T00:00:00.000Z","items":[],"repos":[{"repo":"r","prs":[
            {"number":1,"state":"merged","createdAt":"2025-10-02T00:00:00.000Z","mergedAt":"2025-10-03T00:00:00.000Z"},
            {"number":2,"state":"merged","createdAt":"2025-10-02T00:00:00.000Z","mergedAt":"2025-10-04T00:00:00.000Z"}]}]});
        assert_eq!(
            cycle(&l),
            r#"{"ws":"a","items":[],"createdAt":"2025-10-01T00:00:00.000Z","prOpenedAt":"2025-10-02T00:00:00.000Z","mergedAt":"2025-10-04T00:00:00.000Z","toPrMs":86400000,"toMergeMs":172800000,"totalMs":259200000}"#
        );
    }

    #[test]
    fn work_belongs_to_the_last_pr_opened_before_it() {
        let repo = json!({"repo":"r","claimedPr":2});
        let (a, b) = (
            json!({"number":1,"createdAt":"2025-10-02T00:00:00.000Z"}),
            json!({"number":2,"createdAt":"2025-10-04T00:00:00.000Z"}),
        );
        let mk = |p| mk_cand(&repo, p, ms(str_of(p, "createdAt")));
        let cands = [mk(&a), mk(&b)];
        let day = 86_400_000.0;
        let t = 1_759_363_200_000.0; // 2025-10-02
        assert_eq!(owner(&cands, &[0, 1], t - day), Some(0));
        assert_eq!(owner(&cands, &[0, 1], t + day), Some(0));
        assert_eq!(owner(&cands, &[0, 1], 1_759_622_400_000.0), Some(1));
    }

    #[test]
    fn unknown_open_times_fall_back_to_the_claimed_pr() {
        let repo = json!({"repo":"r","claimedPr":1});
        let (a, b) = (json!({"number":1}), json!({"number":2}));
        let mk = |p| mk_cand(&repo, p, None);
        let cands = [mk(&a), mk(&b)];
        assert_eq!(owner(&cands, &[0, 1], 0.0), Some(0));
    }

    #[test]
    fn a_rerun_follows_a_failure_and_a_killed_run_changes_nothing() {
        let r: Vec<Record> = [
            r#"{"kind":"check","at":1,"repo":"r","command":"t","cls":"x","queuedMs":0,"runMs":0,"exit":1}"#,
            r#"{"kind":"check","at":2,"repo":"r","command":"t","cls":"x","queuedMs":0,"runMs":0,"exit":1,"killed":true}"#,
            r#"{"kind":"check","at":3,"repo":"r","command":"t","cls":"x","queuedMs":0,"runMs":0,"exit":0}"#,
            r#"{"kind":"check","at":4,"repo":"r","command":"t","cls":"x","queuedMs":0,"runMs":0,"exit":0}"#,
        ]
        .iter()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
        let refs: Vec<&Record> = r.iter().collect();
        assert_eq!(check_reruns(&refs), [(3.0, "r")]);
    }
}
