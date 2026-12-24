//! `ci rerun` (`ciRerunMain` in `src/ci-rerun-run.ts`): rerun a check's failed job once, within the flake budget per check and commit.

use std::path::{Path, PathBuf};

use ob_cli::{Env, Git};
use ob_gh::{CheckBucket, CheckRow, run_ids};
use serde_json::{Map, Value, json};

use super::{Host, USAGE, refuse, target_of};
use crate::pr_target::{Flags, Target};
use crate::{Exit, Io};

/// Reruns of one check on one commit before its failure is reported as real.
const RERUN_BUDGET: u64 = 2;

/// Counts kept in the file: the newest.
const KEPT_KEYS: usize = 200;

/// How long `ci rerun` waits for GitHub to show the new attempt, so a checks read right after it does not see the old failure as final.
#[derive(Debug, Clone, Copy)]
pub(super) struct Settle {
    pub(super) tries: u32,
    pub(super) millis: u64,
}

const SETTLE: Settle = Settle {
    tries: 12,
    millis: 5000,
};

/// Where reruns are counted: one small file, keys `<slug>#<pr>@<head>|<check>`.
fn counts_file(meta: &Path) -> PathBuf {
    meta.join("ci-reruns.json")
}

fn key_of(target: &Target, name: &str) -> String {
    format!(
        "{}#{}@{}|{name}",
        target.slug,
        target.pr,
        target.head.as_deref().unwrap_or_default()
    )
}

fn read_counts(meta: &Path) -> Map<String, Value> {
    let parsed = std::fs::read_to_string(counts_file(meta))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());

    match parsed {
        Some(Value::Object(map)) => map
            .into_iter()
            .filter(|(_, count)| count.is_number())
            .collect(),
        _ => Map::new(),
    }
}

/// Add one rerun of `key`; best effort, and the file keeps only the newest keys.
fn bump_count(meta: &Path, key: &str) {
    let counts = read_counts(meta);
    let next = counts
        .get(key)
        .and_then(Value::as_u64)
        .map_or(1, |spent| spent.saturating_add(1));
    let mut kept: Vec<(String, Value)> =
        counts.into_iter().filter(|(name, _)| name != key).collect();

    kept.push((key.to_owned(), json!(next)));
    let from = kept.len().saturating_sub(KEPT_KEYS);
    let map: Map<String, Value> = kept.into_iter().skip(from).collect();
    let file = counts_file(meta);
    let temp = file.with_extension(format!("json.{}.tmp", std::process::id()));

    // the budget is best effort: losing a count costs at most one extra rerun
    if std::fs::write(&temp, format!("{}\n", Value::Object(map))).is_ok() {
        drop(std::fs::rename(&temp, &file));
    }
}

const fn failed(row: &CheckRow) -> bool {
    matches!(row.bucket, CheckBucket::Fail | CheckBucket::Cancel)
}

/// Rerun the job `row` failed in; false when its link is no Actions run or `gh` refused.
fn rerun_row(host: &dyn Host, row: &CheckRow, dir: &Path) -> bool {
    let Some(ids) = run_ids(&row.link) else {
        return false;
    };

    match ids.job.as_deref() {
        Some(job) => host.gh_ok(dir, &["run", "rerun", "--job", job]),
        None => host.gh_ok(dir, &["run", "rerun", &ids.run, "--failed"]),
    }
}

fn settle(host: &dyn Host, target: &Target, check: &str, old_link: &str, wait: Settle) {
    for _ in 0..wait.tries {
        let Ok(rows) = host.rows(target) else {
            return;
        };

        match rows.iter().find(|row| row.name == check) {
            Some(row) if row.link == old_link && failed(row) => host.pause(wait.millis),
            _ => return,
        }
    }
}

/// The line `ci rerun` prints and the exit code of one run.
pub(super) fn rerun_with(
    host: &dyn Host,
    target: &Target,
    check: &str,
    meta: &Path,
    wait: Settle,
) -> (Value, i32) {
    let no = |reason: String| (json!({"rerun": false, "reason": reason}), 1);
    let rows = match host.rows(target) {
        Ok(found) => found,
        Err(why) => return no(why.0),
    };
    let key = key_of(target, check);
    let spent = read_counts(meta)
        .get(&key)
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let Some(row) = rows.iter().find(|row| row.name == check && failed(row)) else {
        return no(format!("no failed check named '{check}'"));
    };

    if spent >= RERUN_BUDGET {
        return no(format!(
            "'{check}' already had {spent} reruns on this commit. Treat the failure as real"
        ));
    }

    if !rerun_row(host, row, &target.dir) {
        let link = if row.link.is_empty() {
            "no link"
        } else {
            &row.link
        };

        return no(format!(
            "'{check}' has no GitHub Actions job to rerun: {link}"
        ));
    }
    bump_count(meta, &key);
    settle(host, target, check, &row.link, wait);

    (
        json!({"rerun": true, "check": check, "spent": spent.saturating_add(1)}),
        0,
    )
}

/// `ci rerun` over `flags`.
pub(super) fn command(
    env: &Env,
    git: &dyn Git,
    host: &dyn Host,
    flags: &Flags,
    io: &mut Io<'_>,
) -> Exit {
    let Some(check) = flags.value("--check") else {
        return refuse(io, USAGE);
    };
    let target = match target_of(env, git, flags, io) {
        Ok(found) => found,
        Err(exit) => return exit,
    };
    let (line, code) = rerun_with(host, &target, check, &env.meta(), SETTLE);

    match writeln!(io.out, "{line}") {
        Ok(()) => Exit::Code(code),
        Err(_) => Exit::Code(1),
    }
}
