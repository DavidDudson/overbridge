//! What became of each step of a workspace's work.
//!
//! Written as the step finishes and kept after the workspace is removed: `<meta>/outcomes/<ws>.json` (0600), with retained copies of receipt files in
//! `<meta>/outcomes/<ws>.files/`. A section that is absent was not recorded, which never means it passed.
//!
//! Bounds: `MAX_ITEMS` entries a section, `MAX_LAYERS` layers a workspace, `MAX_FILE_BYTES` a retained file,
//! `MAX_WORKSPACE_FILE_BYTES` of them a workspace; `MAX_RECORDS` records and `MAX_TOTAL_BYTES` in all, the
//! longest untouched going first.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};

use crate::atomic::{read_json, write_atomic_mode};
use crate::error::FsError;
use crate::lock::{LockPolicy, StateLock, SystemPace};

mod end;
mod sections;

pub use end::{Answer, Cost, End, EndClaim, EndStep, Restart, finish};
pub use sections::{Checks, Decided, Decider, Disposition, Finding, Proposal, PullRequest, Review};

pub const MAX_ITEMS: usize = 100;
pub const MAX_LAYERS: usize = 32;
pub const MAX_TEXT_CHARS: usize = 500;
pub const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
pub const MAX_WORKSPACE_FILE_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_RECORDS: usize = 200;
pub const MAX_TOTAL_BYTES: u64 = 200 * 1024 * 1024;

/// One workspace's record.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Outcome {
    pub updated_at: u64,
    /// Keyed `repo@branch`, so each layer of a stack and each claimed repo keeps its own results.
    pub layers: BTreeMap<String, Layer>,
    /// How the workspace ended; absent until it is removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<End>,
    /// Sections a later release wrote.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// The results of one branch of one repo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Layer {
    pub repo: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub branch: String,
    pub updated_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<Vec<Check>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receipts: Option<Vec<Receipt>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub benchmarks: Option<Vec<Benchmark>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposals: Option<Vec<Proposal>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<PullRequest>,
    /// What shipped, in the agent's words, redacted by its writer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shipped: Option<String>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// How a check's last run or reused result ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckResult {
    Passed,
    Failed,
    Killed,
}

/// One command, redacted by its writer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub command: String,
    pub runs: u64,
    /// Calls answered from an earlier result without running.
    pub reused: u64,
    pub last: CheckResult,
    /// The last answer was a reused one.
    pub last_reused: bool,
    /// How long the last run took.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_ms: Option<u64>,
    pub at: u64,
}

/// What one call to check did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckCall {
    Ran { result: CheckResult, run_ms: u64 },
    Reused(CheckResult),
}

/// One thing the PR had to prove.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub id: String,
    pub title: String,
    pub kind: String,
    /// The published artifact's URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Retained copies, relative to the metadata folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waived: Option<String>,
    /// The [`digest`] of what was captured, which says whether an earlier reference still shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// One measured number of a benchmark receipt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Benchmark {
    pub receipt: String,
    pub name: String,
    pub unit: String,
    pub setup: String,
    pub target: Option<f64>,
    /// Every run of each side, so the count is the length.
    pub before: Vec<f64>,
    pub after: Vec<f64>,
}

/// `text` cut to what a record holds.
#[must_use]
pub fn clipped(text: &str) -> String {
    text.chars().take(MAX_TEXT_CHARS).collect()
}

impl Receipt {
    fn inherit(&mut self, old: &Self) {
        if self.waived.is_some() || self.digest.is_some() && self.digest != old.digest {
            return;
        }
        // an unreadable capture says nothing new, so the earlier one stands
        if self.digest.is_none() {
            self.digest.clone_from(&old.digest);
        }
        if self.url.is_none() {
            self.url.clone_from(&old.url);
        }
        if self.files.is_empty() {
            self.files.clone_from(&old.files);
        }
    }
}

impl Layer {
    /// Count a call to `command`. The longest untouched command goes past the bound.
    pub fn check(&mut self, command: &str, call: CheckCall, at: u64) {
        let command = clipped(command);
        let checks = self.checks.get_or_insert_default();
        let found = checks.iter().position(|check| check.command == command);
        let earlier = found.map(|index| checks.remove(index));
        let (runs, reused, run_ms) = earlier.map_or((0, 0, None), |check| {
            (check.runs, check.reused, check.run_ms)
        });
        let next = match call {
            CheckCall::Ran { result, run_ms } => Check {
                command,
                runs: runs.saturating_add(1),
                reused,
                last: result,
                last_reused: false,
                run_ms: Some(run_ms),
                at,
            },
            CheckCall::Reused(result) => Check {
                command,
                runs,
                reused: reused.saturating_add(1),
                last: result,
                last_reused: true,
                run_ms,
                at,
            },
        };

        checks.push(next);
        let extra = checks.len().saturating_sub(MAX_ITEMS);
        checks.drain(..extra);
    }

    /// Take the manifest's receipts. A reference recorded earlier outlives a later read without one.
    pub fn receipts(&mut self, next: impl IntoIterator<Item = Receipt>) {
        let earlier = self.receipts.take().unwrap_or_default();

        self.receipts = Some(
            next.into_iter()
                .take(MAX_ITEMS)
                .map(|mut receipt| {
                    if let Some(old) = earlier.iter().find(|old| old.id == receipt.id) {
                        receipt.inherit(old);
                    }

                    receipt
                })
                .collect(),
        );
    }

    pub fn proposal(&mut self, next: Proposal) {
        sections::upsert(self.proposals.get_or_insert_default(), next);
    }

    /// Take a read of the PR. A URL recorded earlier outlives a read without one, for the same PR.
    pub fn pull_request(&mut self, mut next: PullRequest) {
        if let Some(old) = self.pr.take().filter(|old| old.number == next.number) {
            next.url = next.url.or(old.url);
            next.state = next.state.or(old.state);
            next.review = next.review.or(old.review);
            next.checks = next.checks.or(old.checks);
            next.title = next.title.or(old.title);
            next.by = next.by.or(old.by);
            next.additions = next.additions.or(old.additions);
            next.deletions = next.deletions.or(old.deletions);
        }
        self.pr = Some(next);
    }

    pub fn benchmarks(&mut self, next: impl IntoIterator<Item = Benchmark>) {
        self.benchmarks = Some(next.into_iter().take(MAX_ITEMS).collect());
    }
}

fn folder(meta: &Path) -> PathBuf {
    meta.join("outcomes")
}

/// A workspace name that stays inside the folder.
fn plain_name(ws: &str) -> bool {
    !ws.is_empty() && !ws.starts_with('.') && !ws.contains('/')
}

fn record_path(meta: &Path, ws: &str) -> PathBuf {
    folder(meta).join(format!("{ws}.json"))
}

fn files_dir(meta: &Path, ws: &str) -> PathBuf {
    folder(meta).join(format!("{ws}.files"))
}

/// The record of `ws`; `None` when nothing was recorded.
///
/// # Errors
///
/// As [`read_json`].
pub fn read(meta: &Path, ws: &str) -> Result<Option<Outcome>, FsError> {
    if !plain_name(ws) {
        return Ok(None);
    }

    read_json(&record_path(meta, ws))
}

/// The branch `ws` holds `repo` on, as the state file says; empty when it holds none.
fn claimed_branch(meta: &Path, ws: &str, repo: &str) -> String {
    read_json::<Value>(&meta.join("state.json"))
        .ok()
        .flatten()
        .and_then(|state| {
            state
                .get("workspaces")?
                .get(ws)?
                .get("repos")?
                .get(repo)?
                .get("branch")?
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

fn private_dir(dir: &Path) -> Result<(), FsError> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(FsError::io(dir))
}

/// Say what became of review findings, in whichever layers of `ws` hold them.
///
/// # Errors
///
/// As [`update`].
pub fn dispose(
    meta: &Path,
    ws: &str,
    at: u64,
    by: Decider,
    findings: &[(&str, Disposition, Option<&str>)],
) -> Result<(), FsError> {
    amend(meta, ws, at, |layer| {
        if let Some(review) = &mut layer.review {
            for &(id, disposition, reason) in findings {
                review.dispose(id, disposition, reason, Decided { at, by });
            }
        }
    })
}

/// Record each proposal on the layer that already holds it, else on its repo's claimed branch.
///
/// # Errors
///
/// As [`update`].
pub fn proposals(
    meta: &Path,
    ws: &str,
    at: u64,
    found: &[(&str, Proposal)],
) -> Result<(), FsError> {
    if found.is_empty() {
        return Ok(());
    }

    locked(meta, ws, |outcome| {
        found.iter().fold(false, |changed, (repo, next)| {
            let holds = |layer: &&Layer| {
                layer.repo == *repo
                    && layer
                        .proposals
                        .iter()
                        .flatten()
                        .any(|old| old.id == next.id && old.file == next.file)
            };
            let branch = outcome.layers.values().find(holds).map_or_else(
                || claimed_branch(meta, ws, repo),
                |layer| layer.branch.clone(),
            );
            let put = put(outcome, (repo, &branch), at, |layer| {
                layer.proposal(Proposal {
                    at: Some(at),
                    ..next.clone()
                });
            });

            put || changed
        })
    })
}

/// Change the layer of `repo`'s claimed branch in `ws`'s record.
///
/// # Errors
///
/// [`FsError`] when the lock cannot be taken, or the record cannot be read or written. An unreadable record is left
/// as it is.
pub fn update(
    meta: &Path,
    ws: &str,
    repo: &str,
    at: u64,
    change: impl FnOnce(&mut Layer),
) -> Result<(), FsError> {
    let branch = claimed_branch(meta, ws, repo);

    update_branch(meta, ws, (repo, &branch), at, change)
}

/// As [`update`], on a branch the caller names.
///
/// # Errors
///
/// As [`update`].
pub fn update_branch(
    meta: &Path,
    ws: &str,
    (repo, branch): (&str, &str),
    at: u64,
    change: impl FnOnce(&mut Layer),
) -> Result<(), FsError> {
    locked(meta, ws, |outcome| put(outcome, (repo, branch), at, change))
}

/// Change one layer of `outcome`; whether that said anything new.
fn put(
    outcome: &mut Outcome,
    (repo, branch): (&str, &str),
    at: u64,
    change: impl FnOnce(&mut Layer),
) -> bool {
    let key = format!("{repo}@{branch}");
    let held = outcome.layers.get(&key);
    let mut layer = held.cloned().unwrap_or_else(|| Layer {
        repo: repo.to_owned(),
        branch: branch.to_owned(),
        ..Layer::default()
    });

    change(&mut layer);
    // a read that says nothing new writes nothing
    if held == Some(&layer) {
        return false;
    }
    layer.updated_at = at;
    outcome.updated_at = at;
    outcome.layers.insert(key, layer);

    true
}

/// Change every layer `ws`'s record already holds.
///
/// # Errors
///
/// As [`update`].
pub fn amend(
    meta: &Path,
    ws: &str,
    at: u64,
    mut change: impl FnMut(&mut Layer),
) -> Result<(), FsError> {
    if read(meta, ws)?.is_none() {
        return Ok(());
    }

    locked(meta, ws, |outcome| {
        let mut changed = false;

        for layer in outcome.layers.values_mut() {
            let before = layer.clone();

            change(layer);
            if *layer != before {
                layer.updated_at = at;
                outcome.updated_at = at;
                changed = true;
            }
        }

        changed
    })
}

/// Read, change and write the record under its own lock; written only when `change` says it changed.
fn locked(meta: &Path, ws: &str, change: impl FnOnce(&mut Outcome) -> bool) -> Result<(), FsError> {
    if !plain_name(ws) {
        return Ok(());
    }
    let dir = folder(meta);

    private_dir(&dir)?;
    let path = record_path(meta, ws);
    let guard = StateLock::acquire(
        &dir.join(format!("{ws}.lock")),
        LockPolicy::default(),
        &SystemPace,
    )?;
    let earlier: Option<Outcome> = read_json(&path)?;
    let new = earlier.is_none();
    let mut outcome = earlier.unwrap_or_default();
    let held = referenced(&outcome);

    if !change(&mut outcome) {
        return Ok(());
    }
    while outcome.layers.len() > MAX_LAYERS {
        let oldest = outcome
            .layers
            .iter()
            .min_by_key(|(_, layer)| layer.updated_at)
            .map(|(key, _)| key.clone());

        oldest.and_then(|key| outcome.layers.remove(&key));
    }
    let mut text = serde_json::to_vec_pretty(&outcome).map_err(|source| FsError::Json {
        path: path.clone(),
        source,
    })?;

    text.push(b'\n');
    write_atomic_mode(&path, &text, 0o600)?;
    // a copy the record no longer names must not count against the bound
    for file in held.difference(&referenced(&outcome)) {
        drop(fs::remove_file(meta.join(file)));
    }
    drop(guard);
    if new {
        prune(meta, ws, MAX_RECORDS, MAX_TOTAL_BYTES);
    }

    Ok(())
}

fn size_of(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.metadata().ok())
        .map(|found| found.len())
        .fold(0, u64::saturating_add)
}

#[must_use]
pub fn digest(bytes: &[u8]) -> String {
    crate::hex(Sha256::digest(bytes).iter().take(16))
}

/// The retained copies the record's receipts point at.
fn referenced(outcome: &Outcome) -> BTreeSet<String> {
    outcome
        .layers
        .values()
        .filter_map(|layer| layer.receipts.as_ref())
        .flatten()
        .flat_map(|receipt| receipt.files.iter().cloned())
        .collect()
}

/// Keep a private copy of a receipt file, named by its content. `None` when it is over a bound or cannot be written.
#[must_use]
pub fn retain(meta: &Path, ws: &str, bytes: &[u8], extension: &str) -> Option<String> {
    let size = u64::try_from(bytes.len()).ok()?;

    if !plain_name(ws) || size > MAX_FILE_BYTES {
        return None;
    }
    let dir = files_dir(meta, ws);
    let name = format!("{}.{extension}", digest(bytes));
    let path = dir.join(&name);

    if !path.exists() {
        if size_of(&dir).saturating_add(size) > MAX_WORKSPACE_FILE_BYTES {
            return None;
        }
        private_dir(&dir).ok()?;
        write_atomic_mode(&path, bytes, 0o600).ok()?;
        prune(meta, ws, MAX_RECORDS, MAX_TOTAL_BYTES);
    }

    Some(format!("outcomes/{ws}.files/{name}"))
}

/// Remove the longest untouched records and their files past `records` or `bytes`, never `keep`'s.
fn prune(meta: &Path, keep: &str, records: usize, bytes: u64) {
    let mut found: Vec<(bool, SystemTime, String, u64)> = fs::read_dir(folder(meta))
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let ws = entry
                .file_name()
                .to_str()?
                .strip_suffix(".json")?
                .to_owned();
            let data = entry.metadata().ok()?;
            let size = data.len().saturating_add(size_of(&files_dir(meta, &ws)));

            Some((ws == keep, data.modified().ok()?, ws, size))
        })
        .collect();

    // newest first, the kept one ahead of all
    found.sort_by(|left, right| (right.0, right.1, &right.2).cmp(&(left.0, left.1, &left.2)));
    let mut total = 0_u64;

    for (index, (kept, _, ws, size)) in found.into_iter().enumerate() {
        total = total.saturating_add(size);
        if !kept && (index >= records || total > bytes) {
            drop(fs::remove_file(record_path(meta, &ws)));
            drop(fs::remove_dir_all(files_dir(meta, &ws)));
        }
    }
}

#[cfg(test)]
mod tests;
