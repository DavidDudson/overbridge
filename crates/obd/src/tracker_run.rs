//! The tracker pass: it runs off the tick, so a slow `gh` never delays the other passes.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::runtime::Handle;

use crate::handler::Core;
use crate::ticker::BusyGuard;

static RUNNING: LazyLock<Arc<AtomicBool>> = LazyLock::new(Arc::default);

/// Sync the tracker in the background unless the last sync still runs.
pub(crate) fn start(root: &Path, rt: &Handle, core: &Arc<Core>) {
    if RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let (root, core) = (root.to_path_buf(), Arc::clone(core));
    let handle = rt.clone();
    let guard = BusyGuard(Arc::clone(&RUNNING));

    rt.spawn_blocking(move || {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });

        let top = |ws: &str| core.tops().get(ws).map(|held| (*held).clone());

        for written in ob_workitem::sync_tracker(
            &root,
            now_ms,
            &top,
            crate::providers::SYNC,
            crate::providers::PROVIDERS.vocabulary(),
        ) {
            if let Some(gh) = core.gh() {
                let query = format!("repo={}&numbers={}", written.repo, written.number);
                handle.block_on(crate::gh_run::answer_invalidate(gh, Some(&query)));
            }
        }
        drop(guard);
    });
}
