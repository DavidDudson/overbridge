//! Which check runs retried a failure, and which commands both failed and passed on the same code.
//! Both are derived from the records, so they work on history written before them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::Hash;

use crate::record::{Check, Record};
use crate::summary::check_gave_up;

/// The exits of a run that says nothing about the code: it timed out, could not start the command or stalled.
/// An exit of 128 or more is a signal, which covers the stall's 137.
const NO_VERDICT: [f64; 3] = [124.0, 126.0, 127.0];
const FIRST_SIGNAL_EXIT: f64 = 128.0;

/// The command's redacted line, else (on old records) its label.
pub(crate) fn command_of(run: &Check) -> &str {
    run.full.as_deref().unwrap_or(&run.command)
}

/// Where and what a run ran: repo, folder and command.
pub(crate) type CommandKey<'a> = (&'a str, &'a str, &'a str);

pub(crate) fn command_key(run: &Check) -> CommandKey<'_> {
    (
        &run.repo,
        run.dir.as_deref().unwrap_or_default(),
        command_of(run),
    )
}

/// The check runs among `records`, oldest first.
pub(crate) fn runs<'a>(records: impl IntoIterator<Item = &'a Record>) -> Vec<&'a Check> {
    let mut runs: Vec<&Check> = records
        .into_iter()
        .filter_map(|rec| {
            if let Record::Check(run) = rec {
                Some(&**run)
            } else {
                None
            }
        })
        .collect();
    runs.sort_by(|left, right| left.at.total_cmp(&right.at));
    runs
}

/// The runs of one workspace that came after a failed run with the same `key`; every other run was a first try.
/// A killed run, or one the queue gave up on, is neither: what came before it still stands.
pub(crate) fn reruns<'a, K: Eq + Hash>(
    runs: &[&'a Check],
    key: impl Fn(&'a Check) -> K,
) -> Vec<&'a Check> {
    let mut failed: HashMap<K, bool> = HashMap::new();
    runs.iter()
        .copied()
        .filter(|run| run.killed != Some(true) && !check_gave_up(run))
        .filter(|run| failed.insert(key(run), run.exit != 0.0) == Some(true))
        .collect()
}

/// Whether the run passed; none when it says nothing about the code.
fn verdict(run: &Check) -> Option<bool> {
    let silent = run.killed == Some(true)
        || check_gave_up(run)
        || run.exit >= FIRST_SIGNAL_EXIT
        || NO_VERDICT
            .iter()
            .any(|exit| (run.exit - exit).abs() < f64::EPSILON);
    (!silent).then_some(run.exit == 0.0)
}

/// A command on one tree.
pub(crate) type TreeKey<'a> = (CommandKey<'a>, &'a str);

/// The key `run` can be flaky under: it has a tree and a verdict.
pub(crate) fn tree_key(run: &Check) -> Option<TreeKey<'_>> {
    verdict(run)?;
    Some((command_key(run), run.tree.as_deref()?))
}

/// The commands and trees that have both a failure and a pass among `runs`, of any workspace.
pub(crate) fn flaky<'a>(runs: impl IntoIterator<Item = &'a Check>) -> BTreeSet<TreeKey<'a>> {
    let mut seen: BTreeMap<TreeKey<'a>, (bool, bool)> = BTreeMap::new();
    for run in runs {
        let (Some(key), Some(passed)) = (tree_key(run), verdict(run)) else {
            continue;
        };
        let entry = seen.entry(key).or_default();
        entry.0 |= passed;
        entry.1 |= !passed;
    }
    seen.into_iter()
        .filter_map(|(key, (passed, failed))| (passed && failed).then_some(key))
        .collect()
}
