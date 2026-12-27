//! The TS server behind obd: its socket, how to find it again when it is down, and how to stop it with obd.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt as _, Full};
use hyper::client::conn::http1;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use tokio::net::UnixStream;

use crate::files::read_pid;
use ob_fs::liveness::pid_alive;

/// A client starts the server at most this often; obd does the same for the one it fronts.
pub const START_LOCK: Duration = Duration::from_secs(30);

/// The body type every response uses, so a proxied reply and an obd-made one are one type.
pub type Body = UnsyncBoxBody<Bytes, hyper::Error>;

/// A body of known bytes.
#[must_use]
pub fn full(bytes: impl Into<Bytes>) -> Body {
    Full::new(bytes.into())
        .map_err(|never| match never {})
        .boxed_unsync()
}

/// Why a request did not get an answer from the upstream.
#[derive(Debug, thiserror::Error)]
pub enum ProxyError {
    #[error("upstream unavailable: {0}")]
    Unavailable(#[source] std::io::Error),
    #[error("upstream request failed: {0}")]
    Failed(#[source] hyper::Error),
}

/// The TS server obd fronts.
#[derive(Debug)]
pub struct Upstream {
    sock: PathBuf,
    pid_file: PathBuf,
    /// argv that starts it (`overbridge serve`); empty means obd never starts it.
    start: Vec<String>,
    last_start: Mutex<Option<Instant>>,
}

impl Upstream {
    /// The socket it listens on.
    #[must_use]
    pub(crate) fn sock(&self) -> &Path {
        &self.sock
    }

    #[must_use]
    pub const fn new(sock: PathBuf, pid_file: PathBuf, start: Vec<String>) -> Self {
        Self {
            sock,
            pid_file,
            start,
            last_start: Mutex::new(None),
        }
    }

    /// Whether a start may be attempted now; if so, records it. At most one per `START_LOCK`.
    pub fn claim_start(&self, now: Instant) -> bool {
        let Ok(mut last) = self.last_start.lock() else {
            return false;
        };
        if self.start.is_empty()
            || last.is_some_and(|time| now.saturating_duration_since(time) < START_LOCK)
        {
            return false;
        }
        *last = Some(now);
        true
    }

    /// Start the upstream detached, if the throttle allows.
    pub fn start_if_due(&self, now: Instant) {
        if !self.claim_start(now) {
            return;
        }
        let Some((program, args)) = self.start.split_first() else {
            return;
        };
        let spawned = tokio::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn();
        match spawned {
            // reaped when it exits, so it never lingers as a zombie of this daemon
            Ok(mut child) => {
                tokio::spawn(async move {
                    let _status = child.wait().await.is_ok();
                });
            }
            Err(err) => tracing::warn!(error = %err, "could not start the upstream"),
        }
    }

    /// Whether `pid` runs the start command: a pid file outlives a crash, and the OS may hand its pid to anything.
    /// Without a procfs there is nothing to read, so the pid file is trusted.
    fn is_upstream(&self, pid: u32) -> bool {
        let Ok(raw) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
            return !Path::new("/proc/self").exists();
        };
        let args: Vec<&[u8]> = raw.split(|right| *right == 0).collect();
        self.start
            .iter()
            .skip(1)
            .all(|want| args.contains(&want.as_bytes()))
    }

    /// Ask the upstream to exit (SIGTERM, which lets it finish what runs). True when a process was signalled.
    pub fn stop(&self) -> bool {
        use rustix::process::{Pid, Signal, kill_process};

        let Some(pid) =
            read_pid(&self.pid_file).filter(|item| pid_alive(*item) && self.is_upstream(*item))
        else {
            return false;
        };
        let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
            return false;
        };
        kill_process(pid, Signal::TERM).is_ok()
    }
}

/// Send `req` to the upstream and hand back its answer unchanged.
///
/// # Errors
///
/// Returns `ProxyError::Unavailable` when the socket cannot be connected, and `ProxyError::Failed` when the handshake or the request fails.
pub async fn forward<ItemB>(
    sock: &Path,
    req: Request<ItemB>,
) -> Result<Response<hyper::body::Incoming>, ProxyError>
where
    ItemB: hyper::body::Body + Send + 'static,
    ItemB::Data: Send,
    ItemB::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let stream = UnixStream::connect(sock)
        .await
        .map_err(ProxyError::Unavailable)?;
    let (mut sender, conn) = http1::handshake(TokioIo::new(stream))
        .await
        .map_err(ProxyError::Failed)?;
    tokio::spawn(async move {
        if let Err(err) = conn.await {
            tracing::debug!(error = %err, "upstream connection ended");
        }
    });
    sender.send_request(req).await.map_err(ProxyError::Failed)
}

/// `POST target` (a path and query) with no body to the upstream; its status. Bounded by `limit`.
///
/// # Errors
///
/// Returns `ProxyError::Unavailable` when the request cannot be built, the upstream cannot be reached or `limit` passes, and `ProxyError::Failed` when the exchange fails.
pub async fn post(sock: &Path, target: &str, limit: Duration) -> Result<u16, ProxyError> {
    let req = Request::post(target)
        .header(hyper::header::HOST, "localhost")
        .header(hyper::header::CONTENT_LENGTH, "0")
        .body(Full::new(Bytes::new()))
        .map_err(|err| ProxyError::Unavailable(std::io::Error::other(err)))?;
    let sent = tokio::time::timeout(limit, async {
        let res = forward(sock, req).await?;
        let status = res.status().as_u16();
        // the body is read so the connection ends cleanly
        let _drained = res.into_body().collect().await.is_ok();
        Ok(status)
    })
    .await;
    sent.unwrap_or_else(|_| Err(ProxyError::Unavailable(std::io::ErrorKind::TimedOut.into())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_is_attempted_once_per_window() {
        let up = Upstream::new("/s".into(), "/p".into(), vec!["x".into()]);
        let t0 = Instant::now();
        assert!(up.claim_start(t0));
        assert!(!up.claim_start(t0 + Duration::from_secs(29)));
        assert!(up.claim_start(t0 + START_LOCK));
    }

    #[test]
    fn with_no_start_command_it_never_starts() {
        let up = Upstream::new("/s".into(), "/p".into(), vec![]);
        assert!(!up.claim_start(Instant::now()));
    }

    #[test]
    fn stop_signals_only_a_live_pid_in_the_pid_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("up.pid");
        let up = Upstream::new("/s".into(), file.clone(), vec![]);
        assert!(!up.stop(), "no pid file");
        std::fs::write(&file, "999999999").unwrap();
        assert!(!up.stop(), "dead pid");
    }

    #[test]
    fn stop_leaves_a_live_pid_that_is_not_the_upstream() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("up.pid");
        let mut other = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        std::fs::write(&file, other.id().to_string()).unwrap();
        let up = Upstream::new("/s".into(), file, vec!["bun".into(), "serve-me".into()]);
        assert!(!up.stop(), "a reused pid is not signalled");
        assert!(
            other.try_wait().unwrap().is_none(),
            "the other process still runs"
        );
        other.kill().unwrap();
        other.wait().unwrap();
    }
}
