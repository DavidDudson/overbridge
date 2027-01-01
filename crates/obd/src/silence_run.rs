//! `POST /refresh/silence` answered in obd.
//!
//! The mention scan of `overbridge silence refresh` (pure parts in `ob_provider_github_run::mention`). The body
//! names the URLs to scan, `{"urls": [...], "force": bool}`. The reply is `{"mentions": {url:
//! time}}`, or a 502 `{"error", "scanned": false}` the caller records as a failed scan (a 502
//! without `scanned` is the proxy's: the upstream is down). The caller decides which URLs are
//! watched and writes `mentions.json`. The scan shares the client and rate gate of the PR list
//! refresh, and the route exists only once [`crate::prlist_run::install`] has built them: otherwise
//! the TS server answers 404 and the caller scans itself.
//!
//! `MentionScan` is what starts that command: each answered refresh of the @prs list runs
//! `overbridge silence refresh` as a bounded child, at most once per `SCAN_EVERY`.

use ob_automation::{Log, Note};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ob_provider_github_run::{GraphQl, NotifSource, PrListService};
use serde_json::{Value, json};

use crate::handler::Reply;
use crate::prlist_run::LiveDeps;

/// The path of the route.
pub const ROUTE: &str = "/refresh/silence";

/// The largest request body: a few hundred URLs.
pub const BODY_MAX: usize = 1 << 20;

type Scanning = Pin<Box<dyn Future<Output = Reply> + Send>>;

/// The scan with its transport erased, so `Core` holds one type.
#[derive(Clone)]
pub struct SilenceHandle(Arc<dyn Fn(Vec<String>, bool) -> Scanning + Send + Sync>);

impl std::fmt::Debug for SilenceHandle {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("SilenceHandle").finish_non_exhaustive()
    }
}

impl SilenceHandle {
    /// The scan over the dependencies a PR list service already holds.
    #[must_use]
    pub fn new<Item: GraphQl + NotifSource>(
        service: PrListService<LiveDeps<Item>>,
        log: Log,
    ) -> Self {
        let log = Arc::new(log);
        Self(Arc::new(move |urls, force| {
            Box::pin(scan(service.clone(), Arc::clone(&log), urls, force))
        }))
    }
}

async fn scan<Item: GraphQl + NotifSource>(
    service: PrListService<LiveDeps<Item>>,
    log: Arc<Log>,
    urls: Vec<String>,
    force: bool,
) -> Reply {
    let found = service.deps().mentions(&urls, force).await;
    let why = found.as_ref().map_or_else(
        |error| format!("failed: {error}"),
        |_found| "read the PRs for mentions".to_owned(),
    );
    let noted = tokio::task::spawn_blocking(move || {
        log.note(&Note::idle(("silence", "mention-scan"), &why));
    });
    if let Err(err) = noted.await {
        tracing::warn!(error = %err, "silence: could not record the mention scan");
    }

    match found {
        Ok(found) => Reply::json(200, &json!({ "mentions": found })),
        Err(error) => Reply::json(502, &json!({ "error": error, "scanned": false })),
    }
}

/// The URLs and `force` of a request body; none when it is not `{"urls": [string, ...]}`.
#[must_use]
pub fn parse_body(bytes: &[u8]) -> Option<(Vec<String>, bool)> {
    let body: Value = serde_json::from_slice(bytes).ok()?;
    let urls = body
        .get("urls")?
        .as_array()?
        .iter()
        .map(|unit| unit.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    let force = body.get("force").and_then(Value::as_bool).unwrap_or(false);
    Some((urls, force))
}

/// Answer one scan. A body that is not a URL list is a 400.
pub async fn answer(handle: &SilenceHandle, bytes: &[u8]) -> Reply {
    match parse_body(bytes) {
        Some((urls, force)) => (handle.0)(urls, force).await,
        None => Reply::json(400, &json!({ "error": "expected {\"urls\": [string]}" })),
    }
}

/// How often a refresh of the @prs list may start a scan.
const SCAN_EVERY: Duration = Duration::from_mins(5);

/// How long one scan may run before it is killed.
const SCAN_LIMIT: Duration = Duration::from_mins(2);

/// Whether a scan may start now: none runs, and the last one started [`SCAN_EVERY`] ago or more.
fn scan_due(running: bool, last: Option<Instant>, now: Instant) -> bool {
    !running && last.is_none_or(|at| now.saturating_duration_since(at) >= SCAN_EVERY)
}

struct Scanner {
    root: PathBuf,
    program: OsString,
    running: AtomicBool,
    last: Mutex<Option<Instant>>,
}

/// The `silence refresh` child and its throttle.
#[derive(Clone)]
pub(crate) struct MentionScan(Arc<Scanner>);

impl MentionScan {
    #[must_use]
    pub(crate) fn new(root: &Path, program: OsString) -> Self {
        Self(Arc::new(Scanner {
            root: root.to_path_buf(),
            program,
            running: AtomicBool::new(false),
            last: Mutex::new(None),
        }))
    }

    /// Start a scan in the background when one is due.
    pub(crate) fn kick(&self) {
        let scanner = Arc::clone(&self.0);

        if scanner.claim(Instant::now()) {
            tokio::spawn(async move { scanner.run().await });
        }
    }
}

impl Scanner {
    fn claim(&self, now: Instant) -> bool {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let due = scan_due(self.running.load(Ordering::SeqCst), *last, now);
        if due {
            self.running.store(true, Ordering::SeqCst);
            *last = Some(now);
        }

        due
    }

    async fn run(&self) {
        if let Err(why) = self.child().await {
            tracing::warn!(%why, "silence: the mention scan failed");
        }
        self.running.store(false, Ordering::SeqCst);
    }

    async fn child(&self) -> Result<(), String> {
        ob_meter::count_spawn(&self.program, ["silence"]);
        let mut cmd = tokio::process::Command::new(&self.program);

        cmd.args(["silence", "refresh"])
            .env("OVERBRIDGE_ROOT", &self.root)
            .env("OVERBRIDGE_CALLER", "daemon")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let started = Instant::now();
        let child = crate::meter::ask(&mut cmd)
            .spawn()
            .map_err(|err| format!("could not start {}: {err}", self.program.to_string_lossy()))?;
        let mut out = tokio::time::timeout(SCAN_LIMIT, child.wait_with_output())
            .await
            .map_err(|_late| format!("timed out after {} s", SCAN_LIMIT.as_secs()))?
            .map_err(|err| format!("could not finish: {err}"))?;

        crate::meter::child("silence refresh", started, &mut out.stderr);

        out.status
            .success()
            .then_some(())
            .ok_or_else(|| String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case::never_ran(false, None, true)]
    #[case::running(true, None, false)]
    #[case::too_soon(false, Some(299), false)]
    #[case::old_enough(false, Some(300), true)]
    fn a_scan_is_due_at_most_once_per_five_minutes(
        #[case] running: bool,
        #[case] ago: Option<u64>,
        #[case] want: bool,
    ) {
        let start = Instant::now();
        let now = start
            .checked_add(Duration::from_secs(ago.unwrap_or(0)))
            .expect("instant");

        assert_eq!(scan_due(running, ago.map(|_| start), now), want);
    }

    #[tokio::test]
    async fn a_scan_runs_silence_refresh_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("calls");
        let script = dir.path().join("ob");
        std::fs::write(
            &script,
            format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
        )
        .expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let scan = MentionScan::new(dir.path(), script.into_os_string());
        let now = Instant::now();

        assert_eq!((scan.0.claim(now), scan.0.claim(now)), (true, false));
        scan.0.run().await;

        assert_eq!(
            std::fs::read_to_string(log).expect("log"),
            "silence refresh\n"
        );
    }

    #[rstest]
    #[case(r#"{"urls":["a","b"]}"#, Some((vec!["a", "b"], false)))]
    #[case(r#"{"urls":[],"force":true}"#, Some((vec![], true)))]
    #[case(r#"{"urls":["a",1]}"#, None)]
    #[case(r#"{"url":"a"}"#, None)]
    #[case("nope", None)]
    fn the_body_is_a_list_of_urls(#[case] body: &str, #[case] want: Option<(Vec<&str>, bool)>) {
        let want = want.map(|(unit, file)| {
            (
                unit.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                file,
            )
        });
        assert_eq!(parse_body(body.as_bytes()), want);
    }
}
