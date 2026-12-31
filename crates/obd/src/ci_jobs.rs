//! Records the CI jobs of the branches this machine's workspaces own (`ob_job::ci`). `ci-jobs/owned.json` remembers
//! each branch, so runs that end after its workspace is gone are still read.
//!
//! The run list is read with its `ETag`: an unchanged branch answers 304, which costs no budget. A run's jobs are read
//! once per attempt, when it has completed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ob_fs::{read_json, write_atomic};
use ob_job::ci::{CI_JOBS_MAX_BYTES, Job};
use ob_proto::state::State;
use ob_time::parse_utc_ms;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const EVERY_MS: u64 = 300_000;
/// How long a branch nothing claims is still read, for the runs it started while it was.
const GRACE_MS: u64 = 24 * 3_600_000;
/// The most requests one pass makes; the branches read longest ago go first.
const MAX_REQUESTS: u32 = 30;
const PER_PAGE: usize = 100;

/// A GitHub REST answer.
pub(crate) struct Answer {
    pub(crate) status: u16,
    pub(crate) etag: Option<String>,
    pub(crate) body: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Owned {
    repo: String,
    slug: String,
    ws: String,
    branch: String,
    pr: Option<u64>,
    /// When the claim was first seen, less one pass: an earlier run is someone else's work on the branch.
    since: Option<u64>,
    /// Spans the claim was gone before it came back.
    #[serde(default)]
    unowned: Vec<(u64, u64)>,
    /// When the claim went: a later run is someone else's too.
    gone: Option<u64>,
    #[serde(default)]
    tried: u64,
    etag: Option<String>,
    /// The attempt last recorded of each run.
    #[serde(default)]
    runs: BTreeMap<u64, u64>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Ledger {
    #[serde(default)]
    tried: u64,
    #[serde(default)]
    branches: BTreeMap<String, Owned>,
}

fn file(meta: &Path) -> PathBuf {
    meta.join("ci-jobs").join("owned.json")
}

fn key(slug: &str, branch: &str, ws: &str) -> String {
    format!("{slug} {branch} {ws}")
}

/// What says which branches are owned.
pub(crate) struct Claims<'a, L> {
    pub(crate) state: &'a State,
    pub(crate) slugs: &'a BTreeMap<String, Option<String>>,
    /// The branches of a branch's stack.
    pub(crate) layers: L,
}

/// The claimed branches, and their stack's layers, of workspaces that are not reviews of someone else's PR.
fn claimed<L: Fn(&str, &str) -> Vec<String>>(
    claims: &Claims<'_, L>,
    now: u64,
) -> BTreeMap<String, Owned> {
    let Claims {
        state,
        slugs,
        layers,
    } = claims;

    state
        .workspaces
        .iter()
        .filter(|(_, work)| work.review.is_none())
        .flat_map(|(ws, work)| {
            let created = work
                .created
                .as_deref()
                .and_then(parse_utc_ms)
                .and_then(|at| u64::try_from(at).ok());
            // the claim may be up to one pass old when first seen
            let since = now.saturating_sub(EVERY_MS).max(created.unwrap_or(0));

            work.repos
                .iter()
                .filter_map(move |(repo, claim)| {
                    let slug = slugs.get(repo)?.clone()?;
                    let branch = claim.branch.clone()?;

                    Some((repo, slug, branch, claim.pr))
                })
                .flat_map(move |(repo, slug, branch, pr)| {
                    layers(repo, &branch)
                        .into_iter()
                        .filter(|layer| *layer != branch)
                        .map(|layer| (layer, None))
                        .chain([(branch.clone(), pr)])
                        .map(move |(branch, pr)| {
                            (
                                key(&slug, &branch, ws),
                                Owned {
                                    repo: repo.clone(),
                                    slug: slug.clone(),
                                    ws: ws.clone(),
                                    branch,
                                    pr,
                                    since: Some(since),
                                    ..Owned::default()
                                },
                            )
                        })
                        .collect::<Vec<_>>()
                })
        })
        .collect()
}

/// `held` brought up to the claims of now.
fn synced(
    held: BTreeMap<String, Owned>,
    mut claimed: BTreeMap<String, Owned>,
    now: u64,
) -> BTreeMap<String, Owned> {
    let mut out: BTreeMap<String, Owned> = held
        .into_iter()
        .filter_map(|(key, old)| {
            let next = match claimed.remove(&key) {
                Some(new) => {
                    let gap = old.gone.zip(new.since).filter(|(from, to)| from < to);

                    Owned {
                        pr: new.pr.or(old.pr),
                        gone: None,
                        unowned: old.unowned.iter().copied().chain(gap).collect(),
                        ..old
                    }
                }
                None => Owned {
                    gone: old.gone.or(Some(now)),
                    ..old
                },
            };
            let live = next
                .gone
                .is_none_or(|gone| now.saturating_sub(gone) < GRACE_MS);

            live.then_some((key, next))
        })
        .collect();
    out.extend(claimed);

    out
}

fn number(value: &Value, key: &str) -> Option<u64> {
    value.get(key)?.as_u64()
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str()
}

fn time(value: &Value, key: &str) -> Option<u64> {
    u64::try_from(parse_utc_ms(text(value, key)?)?).ok()
}

/// Whether `run` is this machine's work: on the branch of the repo itself, not a fork's, while it was owned.
fn ours(owned: &Owned, run: &Value) -> bool {
    let head = run
        .pointer("/head_repository/full_name")
        .and_then(Value::as_str);
    let Some(created) = time(run, "created_at") else {
        return false;
    };

    head.is_some_and(|head| head.eq_ignore_ascii_case(&owned.slug))
        && owned.since.is_none_or(|since| created >= since)
        && owned.gone.is_none_or(|gone| created <= gone)
        && !owned
            .unowned
            .iter()
            .any(|&(from, to)| created > from && created < to)
}

fn job_of(owned: &Owned, run: &Value, job: &Value) -> Option<Job> {
    let listed = run
        .pointer("/pull_requests/0/number")
        .and_then(Value::as_u64);
    let labels = job
        .get("labels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|label| label.as_str().map(str::to_owned))
        .collect();

    Some(Job {
        repo: owned.repo.clone(),
        slug: owned.slug.clone(),
        ws: owned.ws.clone(),
        pr: owned.pr.or(listed),
        branch: owned.branch.clone(),
        run: number(run, "id")?,
        job: number(job, "id")?,
        workflow: text(run, "name").unwrap_or_default().to_owned(),
        name: text(job, "name")?.to_owned(),
        labels,
        attempt: number(job, "run_attempt").unwrap_or(1),
        started_ms: time(job, "started_at"),
        ended_ms: time(job, "completed_at"),
        result: text(job, "conclusion")?.to_owned(),
        private: run.pointer("/repository/private").and_then(Value::as_bool),
    })
}

/// A branch name as a query value.
fn encoded(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// The requests left to one pass.
struct Budget<Get> {
    left: u32,
    /// Set by a refused or failed read, which ends the pass.
    failed: bool,
    get: Get,
}

impl<Get: FnMut(&str, Option<&str>) -> Option<Answer>> Budget<Get> {
    fn ask(&mut self, path: &str, etag: Option<&str>) -> Option<Answer> {
        if self.failed {
            return None;
        }
        self.left = self.left.checked_sub(1)?;
        let answer = (self.get)(path, etag);
        self.failed = answer.is_none();

        answer
    }

    /// Every attempt of every job of `run`; `None` when not all pages could be read.
    fn jobs(&mut self, slug: &str, run: u64) -> Option<Vec<Value>> {
        let mut all = Vec::new();

        for page in 1.. {
            let path = format!(
                "/repos/{slug}/actions/runs/{run}/jobs?filter=all&per_page={PER_PAGE}&page={page}"
            );
            let answer = self
                .ask(&path, None)
                .filter(|answer| answer.status == 200)?;
            let mut body: Value = serde_json::from_str(&answer.body).ok()?;
            let Value::Array(jobs) = body.get_mut("jobs")?.take() else {
                return None;
            };
            let full = jobs.len() == PER_PAGE;
            all.extend(jobs);

            if !full {
                break;
            }
        }

        Some(all)
    }

    /// The jobs of the newly completed attempts on `owned`'s branch, and `owned` as read.
    fn branch(&mut self, mut owned: Owned, now: u64) -> (Owned, Vec<Job>) {
        let path = format!(
            "/repos/{}/actions/runs?branch={}&per_page={PER_PAGE}",
            owned.slug,
            encoded(&owned.branch)
        );
        if self.failed || self.left == 0 {
            return (owned, Vec::new());
        }
        // also on a failed read, so that branch goes last next pass
        owned.tried = now;
        let Some(answer) = self.ask(&path, owned.etag.as_deref()) else {
            return (owned, Vec::new());
        };
        let body = (answer.status == 200)
            .then(|| serde_json::from_str::<Value>(&answer.body).ok())
            .flatten();
        let Some(runs) = body
            .as_ref()
            .and_then(|body| body.get("workflow_runs")?.as_array())
        else {
            return (owned, Vec::new());
        };
        let mut found = Vec::new();
        let mut complete = true;

        for run in runs {
            let (Some(id), Some(attempt)) = (number(run, "id"), number(run, "run_attempt")) else {
                continue;
            };
            let done =
                text(run, "status") == Some("completed") && owned.runs.get(&id) != Some(&attempt);
            if !done || !ours(&owned, run) {
                continue;
            }
            let Some(jobs) = self.jobs(&owned.slug, id) else {
                complete = false;
                continue;
            };
            found.extend(jobs.iter().filter_map(|job| job_of(&owned, run, job)));
            owned.runs.insert(id, attempt);
        }

        // an unread run must not be hidden by the next 304
        owned.etag = answer.etag.filter(|_| complete);

        (owned, found)
    }
}

/// `None` when the last pass is recent or no branch is owned, else whether every read worked.
pub(crate) fn refresh(
    meta: &Path,
    now: u64,
    claims: &Claims<'_, impl Fn(&str, &str) -> Vec<String>>,
    get: impl FnMut(&str, Option<&str>) -> Option<Answer>,
) -> Option<bool> {
    let path = file(meta);
    let held = read_json::<Ledger>(&path)
        .ok()
        .flatten()
        .unwrap_or_default();

    if held.tried > 0 && now.saturating_sub(held.tried) < EVERY_MS {
        return None;
    }

    let mut branches = synced(held.branches, claimed(claims, now), now);
    if branches.is_empty() && !path.exists() {
        return None;
    }
    let mut order: Vec<(u64, String)> = branches
        .iter()
        .map(|(key, owned)| (owned.tried, key.clone()))
        .collect();
    order.sort_unstable();

    let mut budget = Budget {
        left: MAX_REQUESTS,
        failed: false,
        get,
    };
    let mut found = Vec::new();
    for (_, key) in order {
        let Some(owned) = branches.remove(&key) else {
            continue;
        };
        let (read, jobs) = budget.branch(owned, now);
        branches.insert(key, read);
        found.extend(jobs);
    }

    let ledger = Ledger {
        tried: now,
        branches,
    };
    // the rows go first: a lost ledger only reads them again, and they are kept once
    let written = ob_job::ci::append(meta, found, CI_JOBS_MAX_BYTES)
        .map_err(|err| err.to_string())
        .and_then(|_| serde_json::to_vec(&ledger).map_err(|err| err.to_string()))
        .and_then(|body| {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
            }
            write_atomic(&path, &body).map_err(|err| err.to_string())
        });

    if let Err(err) = &written {
        tracing::warn!("watch: could not record CI jobs: {err}");
    }

    Some(!budget.failed && written.is_ok())
}

#[cfg(test)]
#[path = "ci_jobs_tests.rs"]
mod tests;
