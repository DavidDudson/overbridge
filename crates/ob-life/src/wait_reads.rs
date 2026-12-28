//! What waits are judged on beside GitHub: the watch's default-branch read and the machine's CPU samples.

use std::collections::{BTreeMap, BTreeSet};

use ob_ids::GithubRepo;
use ob_proto::state::{Wait, WaitKind};
use ob_watch::{BlockReads, WaitReads};
use serde_json::Value;

use crate::Ctx;
use crate::add::read_repos;

/// A sample covers this many sample intervals; past it is a gap.
const GAP_INTERVALS: u64 = 3;

/// Each registered GitHub repo with the state `main-ci.json` holds for its default branch.
fn main_states(ctx: &Ctx<'_>) -> BTreeMap<String, Option<String>> {
    let stored: Value = std::fs::read_to_string(ctx.env.meta().join("main-ci.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let states: BTreeMap<&str, &str> = ["repos", "others"]
        .iter()
        .filter_map(|key| stored.get(key)?.as_array())
        .flatten()
        .filter_map(|row| Some((row.get("repo")?.as_str()?, row.get("state")?.as_str()?)))
        .collect();

    read_repos(&ctx.env.root)
        .unwrap_or_default()
        .into_iter()
        .filter(|spec| spec.url.parse::<GithubRepo>().is_ok())
        .map(|spec| {
            let state = states
                .get(spec.name.as_str())
                .map(|state| (*state).to_owned());

            (spec.name, state)
        })
        .collect()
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
    let seconds = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"))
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

/// The reads for `waits`, over `items` already read from GitHub. Only what a wait needs is read.
pub(crate) fn wait_reads<'a>(
    ctx: &Ctx<'_>,
    waits: impl Iterator<Item = &'a Wait>,
    items: BlockReads,
) -> WaitReads {
    let kinds: BTreeSet<&str> = waits.map(|wait| wait.kind.as_str()).collect();
    let cpu = kinds.contains(WaitKind::CpuBelow.as_str());

    WaitReads {
        items,
        main: if kinds.contains(WaitKind::MainPasses.as_str()) {
            main_states(ctx)
        } else {
            BTreeMap::new()
        },
        cpu: if cpu { cpu_samples(ctx) } else { Vec::new() },
        cpu_gap_ms: if cpu { gap_ms(ctx) } else { 0 },
    }
}
