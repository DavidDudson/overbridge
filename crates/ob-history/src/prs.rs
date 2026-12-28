//! PR rows and cycles.
//!
//! The links snapshot is read as JSON. Its times are ISO strings in the form `toISOString` writes; any other form counts
//! as unknown.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Map, Value};

use crate::attempts;
use crate::loops::{self, FIX_STAGES, Loops};
use crate::num::num;
use crate::prices::Prices;
use crate::record::{Check, Linked, Record};
use crate::stages;
use crate::summary::{check_failed, check_gave_up};
use crate::time::parse_iso;

/// The string at `key` of a JSON object.
fn str_of<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key).and_then(Value::as_str)
}

/// `Date.parse` of an optional ISO string, none when unknown.
fn ms(iso: Option<&str>) -> Option<f64> {
    iso.and_then(parse_iso)
}

/// `to - from` in ms, or none when either is unknown or `to` is before `from`.
fn between(from: Option<&str>, to: Option<&str>) -> Option<f64> {
    let (left, second) = (ms(from)?, ms(to)?);
    (second >= left).then_some(second - left)
}

/// The items of a JSON array field, none when it is not an array.
fn items<'a>(val: &'a Value, key: &str) -> &'a [Value] {
    val.get(key)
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
            (Some(Value::Number(ch)), Some(Value::Number(count))) => ch.as_f64() == count.as_f64(),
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
    for &index in idx {
        match cands.get(index).and_then(|ch| ch.created) {
            Some(tally) => dated.push((index, tally)),
            None => {
                return idx
                    .iter()
                    .copied()
                    .find(|&job| cands.get(job).is_some_and(Cand::claimed))
                    .or_else(|| idx.last().copied());
            }
        }
    }
    dated.sort_by(|left, second| left.1.total_cmp(&second.1));
    dated
        .iter()
        .rev()
        .find(|data| data.1 <= at)
        .or_else(|| dated.first())
        .map(|data| data.0)
}

/// One check run as a PR counts it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Run {
    at: f64,
    failed: bool,
    /// It came after a failed run of the same command in the same repo.
    rerun: bool,
}

/// The check runs by repo. A run the queue gave up on never ran, and a reused result is no check record.
fn check_runs(records: &[&Record]) -> BTreeMap<String, Vec<Run>> {
    let runs = attempts::runs(records.iter().copied());
    let reruns: HashSet<*const Check> =
        attempts::reruns(&runs, |run| (run.repo.as_str(), run.command.as_str()))
            .into_iter()
            .map(std::ptr::from_ref)
            .collect();

    runs.into_iter()
        .filter(|run| !check_gave_up(run))
        .fold(BTreeMap::new(), |mut repos, run| {
            repos.entry(run.repo.clone()).or_default().push(Run {
                at: run.at,
                failed: check_failed(run),
                rerun: reruns.contains(&std::ptr::from_ref(run)),
            });
            repos
        })
}

/// What a workspace's turns and check runs add to its PR rows, apart from the links.
#[derive(Debug, Clone, Default)]
pub(crate) struct Facts {
    turns: Vec<TurnCost>,
    runs: BTreeMap<String, Vec<Run>>,
    /// From every record, a window's turns aside.
    pub(crate) loops: Loops,
}

#[derive(Debug, Clone, Copy)]
struct TurnCost {
    start: f64,
    cost: Option<f64>,
    has_usage: bool,
}

/// The facts of `records`.
pub(crate) fn facts(records: &[&Record], prices: Option<&Prices>) -> Facts {
    let (turns, _) = stages::fold(records, prices);
    Facts {
        turns: turns
            .iter()
            .map(|turn| TurnCost {
                start: turn.start,
                cost: turn.cost_usd,
                has_usage: turn.usage.is_some(),
            })
            .collect(),
        runs: check_runs(records),
        loops: loops::of(records),
    }
}

impl Facts {
    /// The same facts with another source's loops.
    pub(crate) fn with_loops(self, loops: Loops) -> Self {
        Self { loops, ..self }
    }

    /// Every turn, whether or not it belongs to a PR.
    pub(crate) const fn turn_count(&self) -> usize {
        self.turns.len()
    }
}

/// What the history adds to one PR row.
#[derive(Default)]
struct Acc {
    turns: f64,
    unpriced: f64,
    runs: f64,
    failed: f64,
    reruns: f64,
    /// None when no stage was recorded.
    loops: Option<f64>,
    cost: Option<f64>,
}

fn candidates(links: &Value) -> Vec<Cand<'_>> {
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
    cands
}

/// Add each turn's cost to the PR it belongs to.
fn tally_turns(cands: &[Cand<'_>], turns: &[TurnCost], accs: &mut [Acc]) {
    let all: Vec<usize> = (0..cands.len()).collect();
    for tally in turns {
        let Some(acc) = owner(cands, &all, tally.start).and_then(|index| accs.get_mut(index))
        else {
            continue;
        };
        acc.turns += 1.0;
        if let Some(cost) = tally.cost {
            acc.cost = Some(acc.cost.unwrap_or(0.0) + cost);
        } else if tally.has_usage {
            acc.unpriced += 1.0;
        }
    }
}

/// Count each check run against the one PR of its repo that it belongs to.
fn tally_runs(cands: &[Cand<'_>], runs: &BTreeMap<String, Vec<Run>>, accs: &mut [Acc]) {
    for (repo, runs) in runs {
        let mine: Vec<usize> = cands
            .iter()
            .enumerate()
            .filter(|(_, ch)| ch.name == repo || str_of(ch.repo, "repo") == Some(repo))
            .map(|(index, _)| index)
            .collect();
        for run in runs {
            if let Some(acc) = owner(cands, &mine, run.at).and_then(|index| accs.get_mut(index)) {
                acc.runs += 1.0;
                acc.failed += f64::from(u8::from(run.failed));
                acc.reruns += f64::from(u8::from(run.rerun));
            }
        }
    }
}

/// Every PR's share of the workspace's check runs.
fn attribute_runs(cands: &[Cand<'_>], facts: &Facts) -> Vec<Acc> {
    let mut accs: Vec<Acc> = cands.iter().map(|_| Acc::default()).collect();
    tally_runs(cands, &facts.runs, &mut accs);
    accs
}

/// Count each loop since `since` against the PR the workspace was on.
fn tally_loops(cands: &[Cand<'_>], loops: &Loops, since: f64, accs: &mut [Acc]) {
    let all: Vec<usize> = (0..cands.len()).collect();
    for one in loops.all.iter().filter(|one| one.at >= since) {
        if let Some(acc) = owner(cands, &all, one.at).and_then(|index| accs.get_mut(index)) {
            *acc.loops.get_or_insert(0.0) += 1.0;
        }
    }
}

/// One merged PR of a workspace's links and its loops by kind.
pub(crate) struct Merged<'a> {
    pub repo: &'a str,
    pub number: u64,
    pub at: f64,
    pub loops: [f64; FIX_STAGES.len()],
}

/// The merged PRs of one workspace, each with the loops of the time it was the workspace's PR.
pub(crate) fn merged<'a>(links: &'a Value, loops: &Loops) -> Vec<Merged<'a>> {
    let cands = candidates(links);
    let all: Vec<usize> = (0..cands.len()).collect();
    cands
        .iter()
        .enumerate()
        .filter_map(|(index, ch)| {
            let mine = loops
                .all
                .iter()
                .filter(|one| owner(&cands, &all, one.at) == Some(index));
            Some(Merged {
                repo: str_of(ch.repo, "repo").unwrap_or(ch.name),
                number: ch.pr.get("number").and_then(Value::as_u64)?,
                at: ms(str_of(ch.pr, "mergedAt"))?,
                loops: loops::tally(mine),
            })
        })
        .collect()
}

/// A merged PR's check runs: one workspace's share, or the sum over all of them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrRuns<'a> {
    /// The overbridge repo name, else the PR's `owner/name`.
    pub(crate) repo: &'a str,
    /// `owner/name` and number: the same PR in two workspaces has the same pair.
    pub(crate) key: (&'a str, u64),
    pub(crate) at: f64,
    pub(crate) runs: f64,
    pub(crate) failed: f64,
    pub(crate) reruns: f64,
}

/// The merged PRs of one workspace's links.
pub(crate) fn merged_runs<'a>(facts: &Facts, links: &'a Value) -> Vec<PrRuns<'a>> {
    let cands = candidates(links);
    cands
        .iter()
        .zip(attribute_runs(&cands, facts))
        .filter(|(ch, _)| str_of(ch.pr, "state") == Some("merged"))
        .filter_map(|(ch, acc)| {
            Some(PrRuns {
                repo: str_of(ch.repo, "repo").unwrap_or(ch.name),
                key: (ch.name, ch.pr.get("number").and_then(Value::as_u64)?),
                at: ms(str_of(ch.pr, "mergedAt"))?,
                runs: acc.runs,
                failed: acc.failed,
                reruns: acc.reruns,
            })
        })
        .collect()
}

/// Whether the PR is in the window: the agent worked on it, or it opened or merged then.
fn in_window(since: Option<f64>, ch: &Cand<'_>, acc: &Acc) -> bool {
    since.is_none_or(|since| {
        acc.turns > 0.0
            || acc.runs > 0.0
            || ["createdAt", "mergedAt"]
                .iter()
                .any(|kind| ms(str_of(ch.pr, kind)).is_some_and(|tally| tally >= since))
    })
}

/// One workspace's PR rows and whether each is in the window: the agent worked on it, or it opened or merged then.
fn ws_rows(ws: &str, facts: &Facts, links: &Value, since: Option<f64>) -> Vec<Value> {
    let cands = candidates(links);
    if cands.is_empty() {
        return Vec::new();
    }
    let mut accs: Vec<Acc> = cands
        .iter()
        .map(|_| Acc {
            loops: facts.loops.staged.then_some(0.0),
            ..Acc::default()
        })
        .collect();
    tally_turns(&cands, &facts.turns, &mut accs);
    tally_runs(&cands, &facts.runs, &mut accs);
    tally_loops(&cands, &facts.loops, since.unwrap_or(0.0), &mut accs);

    let item = items(links, "items")
        .first()
        .and_then(|index| str_of(index, "id"))
        .filter(|index| !index.is_empty());
    cands
        .iter()
        .zip(&accs)
        .filter(|(ch, acc)| in_window(since, ch, acc))
        .map(|(ch, acc)| Value::Object(row(ws, ch, acc, item)))
        .collect()
}

/// One PR row; key order is fixed.
fn row(ws: &str, ch: &Cand<'_>, acc: &Acc, item: Option<&str>) -> Map<String, Value> {
    let path = ch.pr;
    let mut meta = Map::new();
    meta.insert("ws".to_owned(), Value::String(ws.to_owned()));
    meta.insert("repo".to_owned(), Value::String(ch.name.to_owned()));
    meta.insert(
        "number".to_owned(),
        path.get("number").cloned().unwrap_or(Value::Null),
    );
    meta.insert(
        "state".to_owned(),
        path.get("state")
            .filter(|text| !text.is_null())
            .cloned()
            .unwrap_or_else(|| Value::String("unknown".to_owned())),
    );
    meta.insert("turns".to_owned(), num(acc.turns));
    meta.insert("unpricedTurns".to_owned(), num(acc.unpriced));
    meta.insert("checkRuns".to_owned(), num(acc.runs));
    meta.insert("checkReruns".to_owned(), num(acc.reruns));
    if let Some(loops) = acc.loops {
        meta.insert("loops".to_owned(), num(loops));
    }
    if let Some(item) = item {
        meta.insert("item".to_owned(), Value::String(item.to_owned()));
    }
    for kind in [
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
        if let Some(val) = path.get(kind).filter(|val| !val.is_null()) {
            meta.insert(kind.to_owned(), val.clone());
        }
    }
    let at = |kind: &str| str_of(path, kind);
    for (key, from, to) in [
        ("openToGreenMs", "createdAt", "firstGreenAt"),
        ("greenToMergeMs", "firstGreenAt", "mergedAt"),
        ("openToMergeMs", "createdAt", "mergedAt"),
        ("reviewWaitMs", "readyAt", "firstReviewAt"),
        ("reviewResolveMs", "firstReviewAt", "approvedAt"),
    ] {
        if let Some(data) = between(at(from), at(to)) {
            meta.insert(key.to_owned(), num(data));
        }
    }
    if let Some(cost) = acc.cost {
        meta.insert("costUsd".to_owned(), num(cost));
    }
    meta
}

/// One workspace's PR rows, every PR in the order of its links.
pub(crate) fn pr_rows(
    ws: &str,
    records: &[&Record],
    links: &Value,
    prices: Option<&Prices>,
) -> Vec<Value> {
    ws_rows(ws, &facts(records, prices), links, None)
}

/// The cycle row of one workspace's links.
pub(crate) fn cycle(links: &Value) -> Option<Map<String, Value>> {
    cycle_row(links).map(|(meta, _)| meta)
}

/// The PR rows of one workspace, kept when the PR was touched in the window (`since`; 0 is all time).
#[must_use]
pub(crate) fn rows_since(ws: &str, facts: &Facts, links: &Value, since: f64) -> Vec<Value> {
    ws_rows(ws, facts, links, Some(since))
}

/// A merged PR, with the turns its PRs view row counts.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MergedPr<'a> {
    pub(crate) at: f64,
    /// The overbridge repo name, as checks record it.
    pub(crate) repo: &'a str,
    pub(crate) number: Option<u64>,
    pub(crate) turns: f64,
}

/// One entry per PR, summing the turns of every workspace that links it.
pub(crate) fn per_pr<'a>(merged: impl Iterator<Item = MergedPr<'a>>) -> Vec<MergedPr<'a>> {
    merged
        .fold(BTreeMap::new(), |mut prs, pr| {
            prs.entry((pr.repo, pr.number))
                .and_modify(|seen: &mut MergedPr<'a>| seen.turns += pr.turns)
                .or_insert(pr);
            prs
        })
        .into_values()
        .collect()
}

/// The PRs of one workspace merged from `since` on that have a turn.
pub(crate) fn merged_since<'a>(facts: &Facts, links: &'a Value, since: f64) -> Vec<MergedPr<'a>> {
    let cands = candidates(links);
    let mut accs: Vec<Acc> = cands.iter().map(|_| Acc::default()).collect();
    tally_turns(&cands, &facts.turns, &mut accs);

    cands
        .iter()
        .zip(&accs)
        .filter(|(ch, acc)| acc.turns > 0.0 && str_of(ch.pr, "state") == Some("merged"))
        .filter_map(|(ch, acc)| {
            Some(MergedPr {
                at: ms(str_of(ch.pr, "mergedAt")).filter(|at| *at >= since)?,
                repo: str_of(ch.repo, "repo").unwrap_or(ch.name),
                number: ch.pr.get("number").and_then(Value::as_u64),
                turns: acc.turns,
            })
        })
        .collect()
}

/// The PR rows of every workspace with no window filter: what `overbridge history --by prs` starts from.
#[must_use]
pub(crate) fn rows_all(linked: &[(Linked<'_>, Loops)], prices: Option<&Prices>) -> Value {
    let mut out = Vec::new();
    for (line, loops) in linked {
        if let Some(links) = line.links {
            let facts = facts(line.records, prices).with_loops(loops.clone());
            out.extend(ws_rows(line.ws, &facts, links, None));
        }
    }
    Value::Array(out)
}

/// The earliest of the times that parse, as the string it was written in.
fn earliest<'a>(times: impl Iterator<Item = Option<&'a str>>) -> Option<&'a str> {
    let mut best: Option<(&str, f64)> = None;
    for tally in times.flatten() {
        if let Some(meta) = parse_iso(tally)
            && best.is_none_or(|second| meta < second.1)
        {
            best = Some((tally, meta));
        }
    }
    best.map(|second| second.0)
}

/// The workspace's cycle: created, first commit, PR opened, merged, with when it merged. None without links or any PR.
fn cycle_row(links: &Value) -> Option<(Map<String, Value>, Option<f64>)> {
    let prs: Vec<&Value> = items(links, "repos")
        .iter()
        .flat_map(|rec| items(rec, "prs"))
        .filter(|path| str_of(path, "state") != Some("closed"))
        .collect();
    if prs.is_empty() {
        return None;
    }
    let mut meta = Map::new();
    meta.insert(
        "ws".to_owned(),
        links.get("ws").cloned().unwrap_or(Value::Null),
    );
    meta.insert(
        "items".to_owned(),
        Value::Array(
            items(links, "items")
                .iter()
                .map(|index| index.get("id").cloned().unwrap_or(Value::Null))
                .collect(),
        ),
    );
    let created = str_of(links, "created");
    let first_commit = earliest(prs.iter().map(|path| str_of(path, "firstCommitAt")));
    let opened = earliest(prs.iter().map(|path| str_of(path, "createdAt")));
    let all_merged = prs.iter().all(|path| {
        str_of(path, "state") == Some("merged") && ms(str_of(path, "mergedAt")).is_some()
    });
    let merged = if all_merged {
        let mut best: Option<(&str, f64)> = None;
        for tally in prs.iter().filter_map(|path| str_of(path, "mergedAt")) {
            if let Some(val) = parse_iso(tally)
                && best.is_none_or(|second| val > second.1)
            {
                best = Some((tally, val));
            }
        }
        best.map(|second| second.0)
    } else {
        None
    };
    for (key, value) in [
        ("createdAt", created),
        ("firstCommitAt", first_commit),
        ("prOpenedAt", opened),
        ("mergedAt", merged),
    ] {
        if let Some(val) = value.filter(|val| !val.is_empty()) {
            meta.insert(key.to_owned(), Value::String(val.to_owned()));
        }
    }
    for (key, from, to) in [
        ("toFirstCommitMs", created, first_commit),
        ("toPrMs", first_commit.or(created), opened),
        ("toMergeMs", opened, merged),
        ("totalMs", created, merged),
    ] {
        if let Some(data) = between(from, to) {
            meta.insert(key.to_owned(), num(data));
        }
    }
    Some((meta, ms(merged)))
}

/// The cycle row of every workspace's links, kept when merged in the window, as a JSON array.
#[must_use]
pub(crate) fn cycles<'a>(links: impl Iterator<Item = &'a Value>, since: f64) -> Value {
    Value::Array(
        links
            .filter_map(cycle_row)
            .filter(|(_, merged)| since == 0.0 || merged.is_some_and(|tally| tally >= since))
            .map(|(meta, _)| Value::Object(meta))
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
        cycle_row(links).map_or_else(String::new, |(meta, _)| Value::Object(meta).to_string())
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
        let line = json!({"ws":"a","created":"2025-10-01T00:00:00.000Z","items":[],"repos":[{"repo":"r","prs":[
            {"number":1,"state":"merged","createdAt":"2025-10-02T00:00:00.000Z","mergedAt":"2025-10-03T00:00:00.000Z"},
            {"number":2,"state":"merged","createdAt":"2025-10-02T00:00:00.000Z","mergedAt":"2025-10-04T00:00:00.000Z"}]}]});
        assert_eq!(
            cycle(&line),
            r#"{"ws":"a","items":[],"createdAt":"2025-10-01T00:00:00.000Z","prOpenedAt":"2025-10-02T00:00:00.000Z","mergedAt":"2025-10-04T00:00:00.000Z","toPrMs":86400000,"toMergeMs":172800000,"totalMs":259200000}"#
        );
    }

    #[test]
    fn work_belongs_to_the_last_pr_opened_before_it() {
        let repo = json!({"repo":"r","claimedPr":2});
        let (left, second) = (
            json!({"number":1,"createdAt":"2025-10-02T00:00:00.000Z"}),
            json!({"number":2,"createdAt":"2025-10-04T00:00:00.000Z"}),
        );
        let mk = |path| mk_cand(&repo, path, ms(str_of(path, "createdAt")));
        let cands = [mk(&left), mk(&second)];
        let day = 86_400_000.0;
        let tally = 1_759_363_200_000.0; // 2025-10-02
        assert_eq!(owner(&cands, &[0, 1], tally - day), Some(0));
        assert_eq!(owner(&cands, &[0, 1], tally + day), Some(0));
        assert_eq!(owner(&cands, &[0, 1], 1_759_622_400_000.0), Some(1));
    }

    #[test]
    fn unknown_open_times_fall_back_to_the_claimed_pr() {
        let repo = json!({"repo":"r","claimedPr":1});
        let (left, second) = (json!({"number":1}), json!({"number":2}));
        let mk = |path| mk_cand(&repo, path, None);
        let cands = [mk(&left), mk(&second)];
        assert_eq!(owner(&cands, &[0, 1], 0.0), Some(0));
    }

    #[test]
    fn a_rerun_follows_a_failure_and_a_killed_run_changes_nothing() {
        let rec: Vec<Record> = [
            r#"{"kind":"check","at":1,"repo":"r","command":"t","cls":"x","queuedMs":0,"runMs":0,"exit":1}"#,
            r#"{"kind":"check","at":2,"repo":"r","command":"t","cls":"x","queuedMs":0,"runMs":0,"exit":1,"killed":true}"#,
            r#"{"kind":"check","at":3,"repo":"r","command":"t","cls":"x","queuedMs":0,"runMs":0,"exit":0}"#,
            r#"{"kind":"check","at":4,"repo":"r","command":"t","cls":"x","queuedMs":0,"runMs":0,"exit":0}"#,
        ]
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
        let refs: Vec<&Record> = rec.iter().collect();
        let flags: Vec<(f64, bool, bool)> = check_runs(&refs)["r"]
            .iter()
            .map(|run| (run.at, run.failed, run.rerun))
            .collect();
        assert_eq!(
            flags,
            [
                (1.0, true, false),
                (2.0, false, false),
                (3.0, false, true),
                (4.0, false, false)
            ]
        );
    }

    #[test]
    fn a_stack_splits_the_runs_and_a_reused_or_gave_up_result_is_none() {
        let rec: Vec<Record> = [
            r#"{"kind":"check","at":1759406400000,"repo":"r","command":"t","cls":"x","queuedMs":0,"runMs":0,"exit":1}"#,
            r#"{"kind":"check","at":1759579200000,"repo":"r","command":"t","cls":"x","queuedMs":0,"runMs":0,"exit":0}"#,
            r#"{"kind":"check-reuse","at":1759579300000,"repo":"r","command":"t","cls":"x","outcome":"reused"}"#,
            r#"{"kind":"check","at":1759579400000,"repo":"r","command":"t","cls":"x","queuedMs":0,"runMs":0,"exit":75}"#,
        ]
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
        let refs: Vec<&Record> = rec.iter().collect();
        let links = json!({"repos":[{"repo":"r","slug":"o/r","prs":[
            {"number":1,"state":"merged","createdAt":"2025-10-02T00:00:00.000Z","mergedAt":"2025-10-06T00:00:00.000Z"},
            {"number":2,"state":"merged","createdAt":"2025-10-04T00:00:00.000Z","mergedAt":"2025-10-06T00:00:00.000Z"}]}]});

        let shares: Vec<(u64, f64, f64, f64)> = merged_runs(&facts(&refs, None), &links)
            .iter()
            .map(|one| (one.key.1, one.runs, one.failed, one.reruns))
            .collect();

        assert_eq!(shares, [(1, 1.0, 1.0, 0.0), (2, 1.0, 0.0, 1.0)]);
    }
}
