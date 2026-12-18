//! The serve loop's timers, the pass state they share, and the small decisions the loop makes about them.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{BodyExt as _, Empty, Limited};
use hyper::{Method, Request};

use crate::files::Hold;
use crate::upstream::{ProxyError, Upstream, forward};

/// What wakes the serve loop on a timer.
#[derive(Clone, Copy)]
pub(crate) enum Beat {
    Idle,
    Keepalive,
    Sweep,
    Pass,
    Watch,
    Export,
}

/// The daemon's timers; a pass, watch or export timer exists only while the daemon runs that duty.
pub(crate) struct Beats {
    pub(crate) idle: tokio::time::Interval,
    pub(crate) keepalive: tokio::time::Interval,
    pub(crate) sweep: tokio::time::Interval,
    pub(crate) pass: Option<tokio::time::Interval>,
    pub(crate) watch: Option<tokio::time::Interval>,
    pub(crate) export: Option<tokio::time::Interval>,
}

impl Beats {
    /// The next timer to fire.
    pub(crate) async fn next(&mut self) -> Beat {
        tokio::select! {
            _ = self.idle.tick() => Beat::Idle,
            _ = self.keepalive.tick() => Beat::Keepalive,
            _ = self.sweep.tick() => Beat::Sweep,
            () = tick_opt(&mut self.pass) => Beat::Pass,
            () = tick_opt(&mut self.watch) => Beat::Watch,
            () = tick_opt(&mut self.export) => Beat::Export,
        }
    }
}

/// A timer that skips the ticks it missed while its work ran.
pub(crate) fn delayed(period: Duration) -> tokio::time::Interval {
    let mut every = tokio::time::interval(period);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    every
}

/// Wait for the timer's next tick; never, when the daemon has no such duty.
async fn tick_opt(beat: &mut Option<tokio::time::Interval>) {
    match beat {
        Some(every) => {
            every.tick().await;
        }
        None => std::future::pending().await,
    }
}

/// What the pass ticker shares between its ticks.
pub(crate) struct PassState {
    pub(crate) busy: Arc<std::sync::atomic::AtomicBool>,
    pub(crate) last:
        Arc<std::sync::Mutex<std::collections::HashMap<crate::pass::PassName, Duration>>>,
    pub(crate) epoch: Instant,
}

/// Ask the upstream to exit, when the daemon going is the one that fronts it.
pub(crate) fn stop_upstream(upstream: Option<&Upstream>, ours: bool) {
    if let Some(up) = upstream.filter(|_| ours) {
        // the server behind a daemon that is going has no front, and the next start brings up both
        if up.stop() {
            tracing::info!("asked the upstream to exit");
        }
    }
}

/// The passes this daemon holds in its marker: the export only while `perf.live-export` leaves it on, since the TS server
/// stands down for any pass the marker names.
#[must_use]
pub(crate) fn owned_passes(
    asked: &[crate::pass::PassName],
    live_export: bool,
) -> Vec<crate::pass::PassName> {
    asked
        .iter()
        .copied()
        .filter(|item| live_export || *item != crate::pass::PassName::Export)
        .collect()
}

/// Why the sweep tick ends the daemon, if it does: its code is gone, or another start took its pid file or socket.
#[must_use]
pub(crate) const fn sweep_exit(worker_gone: bool, hold: Hold) -> Option<&'static str> {
    if worker_gone {
        return Some("daemon code was removed by an upgrade");
    }
    match hold {
        Hold::Held => None,
        Hold::PidTaken => Some("lost the pid file to another start"),
        Hold::SocketReplaced => Some("lost the socket to another start"),
    }
}

/// How long `/status` waits for the upstream's counters before answering with its own alone.
const STATUS_UPSTREAM_WAIT: Duration = Duration::from_secs(1);
/// The upstream's `/status` is a few KiB of counters.
const STATUS_BODY_MAX: usize = 1 << 20;

pub(crate) async fn upstream_status(upstream: Option<&Upstream>) -> Option<serde_json::Value> {
    let up = upstream?;
    let req = Request::builder()
        .method(Method::GET)
        .uri("/status")
        .header("host", "obd")
        .body(Empty::<Bytes>::new())
        .ok()?;
    let fetch = async {
        let resp = match forward(up.sock(), req).await {
            Ok(resp) => resp,
            Err(err) => {
                // streams and status calls may be all the traffic there is, so they bring a dead server back too
                if matches!(err, ProxyError::Unavailable(_)) {
                    up.start_if_due(Instant::now());
                }
                return None;
            }
        };
        if !resp.status().is_success() {
            return None;
        }
        let bytes = Limited::new(resp.into_body(), STATUS_BODY_MAX)
            .collect()
            .await
            .ok()?
            .to_bytes();
        serde_json::from_slice(&bytes).ok()
    };
    tokio::time::timeout(STATUS_UPSTREAM_WAIT, fetch)
        .await
        .ok()
        .flatten()
}
