//! `--by flaky`: the commands that fail and pass on the same code, and the time spent rerunning.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::attempts::{self, CommandKey};
use crate::num::{js_str, num};
use crate::record::{Check, Record};
use crate::report::duration;

/// The commands the text view lists.
const SHOWN: usize = 25;

#[derive(Debug, Clone, Copy, Default)]
struct Tally {
    runs: f64,
    reruns: f64,
    rerun_ms: f64,
    flaky: f64,
}

/// One command's row.
#[derive(Debug)]
pub(crate) struct Row<'a> {
    key: CommandKey<'a>,
    tally: Tally,
}

/// The commands with a rerun or a flaky tree among the runs from `since`, flakiest first, then by time rerun.
/// Whether a run is a rerun is read from its workspace's whole history.
pub(crate) fn rows(all: &[(String, Vec<Record>)], since: f64) -> Vec<Row<'_>> {
    let per_ws: Vec<Vec<&Check>> = all
        .iter()
        .map(|(_, records)| attempts::runs(records))
        .collect();
    let windowed = || {
        per_ws
            .iter()
            .flatten()
            .copied()
            .filter(|run| run.at >= since)
    };
    let mut tallies: BTreeMap<CommandKey<'_>, Tally> = BTreeMap::new();

    for run in windowed() {
        tallies.entry(attempts::command_key(run)).or_default().runs += 1.0;
    }
    let reruns = per_ws
        .iter()
        .flat_map(|runs| attempts::reruns(runs, attempts::command_key))
        .filter(|run| run.at >= since);
    for run in reruns {
        let tally = tallies.entry(attempts::command_key(run)).or_default();
        tally.reruns += 1.0;
        tally.rerun_ms += run.run_ms;
    }
    for (key, _) in attempts::flaky(windowed()) {
        tallies.entry(key).or_default().flaky += 1.0;
    }

    let mut rows: Vec<Row<'_>> = tallies
        .into_iter()
        .filter(|(_, tally)| tally.reruns > 0.0 || tally.flaky > 0.0)
        .map(|(key, tally)| Row { key, tally })
        .collect();
    rows.sort_by(|left, right| {
        right
            .tally
            .flaky
            .total_cmp(&left.tally.flaky)
            .then_with(|| right.tally.rerun_ms.total_cmp(&left.tally.rerun_ms))
    });
    rows
}

fn totals(rows: &[Row<'_>]) -> (f64, f64) {
    rows.iter().fold((0.0, 0.0), |(reruns, ms), row| {
        (reruns + row.tally.reruns, ms + row.tally.rerun_ms)
    })
}

fn row_json(row: &Row<'_>) -> Value {
    let (repo, dir, command) = row.key;
    let mut model = Map::new();
    model.insert("repo".to_owned(), Value::String(repo.to_owned()));
    model.insert("command".to_owned(), Value::String(command.to_owned()));
    if !dir.is_empty() {
        model.insert("dir".to_owned(), Value::String(dir.to_owned()));
    }
    model.insert("runs".to_owned(), num(row.tally.runs));
    model.insert("reruns".to_owned(), num(row.tally.reruns));
    model.insert("rerunMs".to_owned(), num(row.tally.rerun_ms));
    model.insert("flakyTrees".to_owned(), num(row.tally.flaky));
    Value::Object(model)
}

pub(crate) fn to_json(rows: &[Row<'_>]) -> Value {
    let (reruns, ms) = totals(rows);
    let mut model = Map::new();
    model.insert("reruns".to_owned(), num(reruns));
    model.insert("rerunMs".to_owned(), num(ms));
    model.insert(
        "commands".to_owned(),
        Value::Array(rows.iter().map(row_json).collect()),
    );
    Value::Object(model)
}

pub(crate) fn lines(rows: &[Row<'_>]) -> Vec<String> {
    let (reruns, ms) = totals(rows);
    let head = format!(
        "{} reruns after a failure, {} spent rerunning",
        js_str(reruns),
        duration(ms)
    );
    let table = rows.iter().take(SHOWN).map(|row| {
        let (repo, dir, command) = row.key;
        let folder = if dir.is_empty() {
            String::new()
        } else {
            format!(" ({dir})")
        };
        format!(
            "{:>5} {:>6} {:>9} {:>5}  {repo}{folder}  {command}",
            js_str(row.tally.flaky),
            js_str(row.tally.reruns),
            duration(row.tally.rerun_ms),
            js_str(row.tally.runs),
        )
    });
    [
        head,
        String::new(),
        "flaky reruns rerunning  runs  command".to_owned(),
    ]
    .into_iter()
    .chain(table)
    .collect()
}

#[cfg(test)]
#[path = "flaky_tests.rs"]
mod tests;
