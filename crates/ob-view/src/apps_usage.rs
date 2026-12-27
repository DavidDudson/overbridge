use std::collections::BTreeMap;

use ob_proto::gui::{AppUsage, AppsUsage, Figure};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordIn {
    pub workspace: String,
    pub repo: String,
    pub id: String,
    pub pid: u32,
    pub started_at_ms: u64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SampleIn {
    pub pid: u32,
    pub pgid: u32,
    pub rss_kb: u64,
    pub cpu_seconds: f64,
    /// Share of the GPUs, only where processes can be read.
    #[serde(default)]
    pub gpu_pct: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Previous {
    pub at_ms: u64,
    pub cpu_seconds: BTreeMap<u32, f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Input {
    pub now_ms: u64,
    pub apps: Vec<RecordIn>,
    pub samples: Vec<SampleIn>,
    #[serde(default)]
    pub previous: Option<Previous>,
}

fn cpu_pct(group: &[SampleIn], previous: &Previous, now_ms: u64) -> Option<Figure> {
    let wall = now_ms.checked_sub(previous.at_ms).filter(|ms| *ms > 0)?;
    let used: f64 = group
        .iter()
        .map(|sample| {
            let before = previous.cpu_seconds.get(&sample.pid).copied();

            (sample.cpu_seconds - before.unwrap_or(0.0)).max(0.0)
        })
        .sum();

    Some(Figure::from(
        used * 100_000.0 / f64::from(u32::try_from(wall).unwrap_or(u32::MAX)),
    ))
}

#[must_use]
pub fn apps_usage(input: Input) -> AppsUsage {
    let mut groups: BTreeMap<u32, Vec<SampleIn>> = BTreeMap::new();
    for sample in input.samples {
        groups.entry(sample.pgid).or_default().push(sample);
    }
    let rows = input
        .apps
        .into_iter()
        .filter_map(|app| {
            let group = groups.get(&app.pid)?;

            Some(AppUsage {
                cpu_pct: input
                    .previous
                    .as_ref()
                    .and_then(|previous| cpu_pct(group, previous, input.now_ms)),
                memory_kb: group.iter().map(|sample| sample.rss_kb).sum(),
                gpu_pct: group
                    .iter()
                    .filter_map(|sample| sample.gpu_pct)
                    .reduce(|sum, share| sum + share)
                    .map(Figure::from),
                up_seconds: input.now_ms.saturating_sub(app.started_at_ms) / 1000,
                workspace: app.workspace,
                repo: app.repo,
                id: app.id,
            })
        })
        .collect();

    AppsUsage { rows }
}
