use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use ob_proc::usage::{ProcNode, Snapshot};
use ob_proc::{GroupSample, Procs};
use ob_view::apps_usage::{Input, Previous, RecordIn, SampleIn, apps_usage};
use serde_json::json;

use crate::apps_watch;
use crate::handler::{Core, Reply};
use crate::view_run::now_ms;

pub(crate) const KEY: &str = "apps-usage";
const LEASE: Duration = Duration::from_secs(6);
const LIMIT: Duration = Duration::from_secs(5);
const WINDOW_MS: u64 = 1_000;

#[derive(Debug, Default)]
struct Held {
    read: Option<Instant>,
    previous: Option<Previous>,
}

#[derive(Debug, Default)]
pub(crate) struct UsageLease(Mutex<Held>);

impl UsageLease {
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn wanted(&self, now: Instant) -> bool {
        self.held()
            .read
            .is_some_and(|read| now.saturating_duration_since(read) < LEASE)
    }

    fn read(&self, now: Instant) -> Option<Previous> {
        let live = self.wanted(now);
        let mut held = self.held();
        held.read = Some(now);
        if !live {
            held.previous = None;
        }

        held.previous.clone()
    }

    fn keep(&self, previous: Previous) {
        let mut held = self.held();
        if held
            .previous
            .as_ref()
            .is_none_or(|kept| previous.at_ms.saturating_sub(kept.at_ms) >= WINDOW_MS)
        {
            held.previous = Some(previous);
        }
    }
}

fn records(root: &Path) -> Vec<RecordIn> {
    apps_watch::recorded(root)
        .into_iter()
        .filter_map(|(workspace, repo, id)| {
            let record = ob_apps::read_record(root, &workspace, &repo, &id)?;

            Some(RecordIn {
                workspace,
                repo,
                id,
                pid: record.pid,
                started_at_ms: record.started_at_ms,
            })
        })
        .collect()
}

async fn samples() -> Option<Vec<GroupSample>> {
    let procs = Procs::system();
    let sampled = tokio::spawn(async move { procs.group_samples().await });

    tokio::time::timeout(LIMIT, sampled).await.ok()?.ok()?
}

fn unreadable() -> Reply {
    Reply::json(502, &json!({ "error": "cannot sample the apps" }))
}

/// The GPU share of every process the last usage pass read one for.
fn gpu_shares(snapshot: &Snapshot) -> BTreeMap<u32, f64> {
    let mut left: Vec<&ProcNode> = snapshot
        .groups
        .iter()
        .flat_map(|group| &group.roots)
        .collect();
    let mut shares = BTreeMap::new();
    while let Some(node) = left.pop() {
        shares.extend(node.gpu_percent.map(|share| (node.pid, share)));
        left.extend(&node.children);
    }
    shares
}

pub(crate) async fn reply(core: &Core) -> Option<Reply> {
    let root = core.view()?.root.clone();
    let previous = core.apps_usage().read(Instant::now());
    let apps = tokio::task::spawn_blocking(move || records(&root)).await;
    let (Ok(apps), Some(samples)) = (apps, samples().await) else {
        return Some(unreadable());
    };
    let now_ms = now_ms();
    let held = core.usage().last();
    let gpu = held.as_deref().map_or_default(gpu_shares);

    core.apps_usage().keep(Previous {
        at_ms: now_ms,
        cpu_seconds: samples
            .iter()
            .map(|sample| (sample.pid, sample.cpu_seconds))
            .collect(),
    });
    let model = apps_usage(Input {
        now_ms,
        apps,
        samples: samples
            .into_iter()
            .map(|sample| SampleIn {
                pid: sample.pid,
                pgid: sample.pgid,
                rss_kb: sample.rss_kb,
                cpu_seconds: sample.cpu_seconds,
                gpu_pct: gpu.get(&sample.pid).copied(),
            })
            .collect(),
        previous: previous.filter(|kept| now_ms.saturating_sub(kept.at_ms) >= WINDOW_MS),
    });

    Some(Reply::json(200, &json!(model)))
}

#[cfg(test)]
mod tests {

    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn apps_are_watched_only_shortly_after_a_read() {
        let lease = UsageLease::default();
        let at = Instant::now();
        let after = |seconds| at + Duration::from_secs(seconds);

        assert!(!lease.wanted(at));
        assert!(lease.read(at).is_none());
        lease.keep(Previous {
            at_ms: 7,
            cpu_seconds: BTreeMap::new(),
        });

        assert_eq!(
            [lease.wanted(after(5)), lease.wanted(after(6))],
            [true, false]
        );
        assert_eq!(lease.read(after(2)).map(|kept| kept.at_ms), Some(7));
        let sampled = |at_ms| {
            lease.keep(Previous {
                at_ms,
                cpu_seconds: BTreeMap::new(),
            });
            lease.read(after(2)).map(|kept| kept.at_ms)
        };
        assert_eq!([sampled(1_006), sampled(1_007)], [Some(7), Some(1_007)]);
        assert!(lease.read(after(60)).is_none());
    }
}
