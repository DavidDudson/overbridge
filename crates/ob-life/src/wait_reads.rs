//! What waits are judged on beside their PRs and issues: the watch's default-branch read, the machine's CPU samples
//! and the workflow runs.

use std::collections::{BTreeMap, BTreeSet};

use ob_ids::GithubRepo;
use ob_proto::state::{Wait, WaitKind};
use ob_watch::{BlockReads, MainBranch, RunKey, Runs, WaitReads, run_key};
use serde_json::Value;

use crate::Ctx;
use crate::add::read_repos;
use crate::run_read::read_runs;

/// A sample covers this many sample intervals; past it is a gap.
const GAP_INTERVALS: u64 = 3;

/// Each registered GitHub repo as `main-ci.json` holds its default branch, and when that was read.
fn main_branches(ctx: &Ctx<'_>) -> (Option<BTreeMap<String, MainBranch>>, u64) {
    let stored: Value = std::fs::read_to_string(ctx.env.meta().join("main-ci.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let listed = |key: &str| {
        stored
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let states: BTreeMap<&str, &str> = listed("repos")
        .chain(listed("others"))
        .filter_map(|row| Some((row.get("repo")?.as_str()?, row.get("state")?.as_str()?)))
        .collect();
    let branch = |name: &str| {
        states.get(name).map_or(MainBranch::Unread, |state| {
            MainBranch::State((*state).to_owned())
        })
    };
    let branches = read_repos(&ctx.env.root).ok().map(|specs| {
        specs
            .into_iter()
            .filter(|spec| spec.url.parse::<GithubRepo>().is_ok())
            .map(|spec| {
                let read = branch(&spec.name);

                (spec.name, read)
            })
            .collect()
    });

    (
        branches,
        stored.get("at").and_then(Value::as_u64).unwrap_or(0),
    )
}

fn cpu_samples(ctx: &Ctx<'_>) -> Vec<(u64, f64)> {
    let text = std::fs::read_to_string(ctx.env.meta().join("usage-history/@machine.jsonl"))
        .unwrap_or_default();

    text.lines()
        .filter_map(|line| {
            let row: Value = serde_json::from_str(line).ok()?;

            Some((row.get("at")?.as_u64()?, row.get("cpu")?.as_f64()?))
        })
        .collect()
}

fn gap_ms(ctx: &Ctx<'_>) -> u64 {
    let seconds = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"), ctx.env.vocabulary)
        .ok()
        .and_then(|layers| {
            layers
                .to_json()
                .pointer("/perf/usage-interval-seconds")?
                .as_u64()
        })
        .unwrap_or(60);

    // the server samples every 10 s at the most often
    seconds.max(10).saturating_mul(GAP_INTERVALS * 1_000)
}

/// Each workflow the waits name, read once; one whose read failed is left out.
fn runs(ctx: &Ctx<'_>, keys: BTreeSet<RunKey>, fresh: bool) -> BTreeMap<RunKey, Runs> {
    if keys.is_empty() {
        return BTreeMap::new();
    }
    let Ok(specs) = read_repos(&ctx.env.root) else {
        return BTreeMap::new();
    };

    keys.into_iter()
        .filter_map(|key| {
            let (repo, workflow, branch) = &key;
            let slug = specs
                .iter()
                .find(|spec| spec.name == *repo)
                .and_then(|spec| spec.url.parse::<GithubRepo>().ok());
            let read = match slug {
                Some(slug) => read_runs(ctx, &slug.to_string(), (workflow, branch), fresh)?,
                None => Runs::UnknownRepo,
            };

            Some((key, read))
        })
        .collect()
}

/// The reads for `waits`, over `items` already read from GitHub. Only what a wait needs is read.
pub(crate) fn wait_reads<'a>(
    ctx: &Ctx<'_>,
    waits: impl Iterator<Item = &'a Wait>,
    items: BlockReads,
    fresh: bool,
) -> WaitReads {
    let waits: Vec<&Wait> = waits.collect();
    let kinds: BTreeSet<&str> = waits.iter().map(|wait| wait.kind.as_str()).collect();
    let keys = waits
        .iter()
        .filter(|wait| wait.kind == WaitKind::RunDone)
        .filter_map(|wait| run_key(wait))
        .collect();
    let cpu = kinds.contains(WaitKind::CpuBelow.as_str());

    let (main, main_at) = if kinds.contains(WaitKind::MainPasses.as_str()) {
        main_branches(ctx)
    } else {
        (None, 0)
    };

    WaitReads {
        items,
        main,
        main_at,
        cpu: if cpu { cpu_samples(ctx) } else { Vec::new() },
        cpu_gap_ms: if cpu { gap_ms(ctx) } else { 0 },
        runs: runs(ctx, keys, fresh),
    }
}
