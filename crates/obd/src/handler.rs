//! What the daemon answers, with no socket in sight: the version gate and `/status`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use hyper::Method;
use hyper::header::HeaderMap;
use serde_json::json;
use tokio::sync::Notify;

use crate::version::{BuildId, parse_build_time, should_replace};

pub const VERSION_HEADER: &str = "x-overbridge-version";
/// The caller's build time (seconds since epoch), sent only when it has one.
pub const BUILD_HEADER: &str = "x-overbridge-build";

/// A daemon with no request for this long, and nothing running, exits.
pub const IDLE_EXIT: Duration = Duration::from_mins(10);

/// What every request reads: who this daemon is, and whether it is on its way out.
#[derive(Debug)]
pub struct Core {
    pub id: BuildId,
    pub pid: u32,
    started: Instant,
    last_request: std::sync::Mutex<Instant>,
    draining: AtomicBool,
    shutdown: Notify,
}

impl Core {
    #[must_use]
    pub fn new(id: BuildId, pid: u32, started: Instant) -> Self {
        Self {
            id,
            pid,
            started,
            last_request: std::sync::Mutex::new(started),
            draining: AtomicBool::new(false),
            shutdown: Notify::new(),
        }
    }

    #[must_use]
    pub fn draining(&self) -> bool {
        self.draining.load(Ordering::SeqCst)
    }

    /// Stop answering new work and wake whoever waits on `shutdown`.
    pub fn drain(&self) {
        self.draining.store(true, Ordering::SeqCst);
        self.shutdown.notify_one();
    }

    /// Resolves once something called `drain`, even if it did so first.
    pub async fn drained(&self) {
        self.shutdown.notified().await;
    }

    fn touch(&self, now: Instant) {
        if let Ok(mut last) = self.last_request.lock() {
            *last = now;
        }
    }

    /// How long since the last request.
    #[must_use]
    pub fn idle_for(&self, now: Instant) -> Duration {
        self.last_request
            .lock()
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(*last))
    }
}

/// A status and a JSON body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: String,
}

fn json_reply(status: u16, body: &serde_json::Value) -> Reply {
    Reply {
        status,
        body: body.to_string(),
    }
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// One request. A caller of another build gets a 409; only one of a newer build also makes this daemon go, so builds
/// running side by side (an older pane that outlived an upgrade, a dev checkout) cannot keep killing each other's daemon.
#[must_use]
pub fn handle(
    core: &Core,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    now: Instant,
) -> Reply {
    core.touch(now);

    if let Some(theirs) =
        header(headers, VERSION_HEADER).filter(|v| !v.is_empty() && *v != core.id.version)
    {
        let client = BuildId {
            version: theirs.to_owned(),
            build_time: parse_build_time(header(headers, BUILD_HEADER)),
        };
        if should_replace(&client, &core.id) {
            core.drain();
        }
        return json_reply(
            409,
            &json!({ "error": "version mismatch", "server": core.id.version, "client": theirs }),
        );
    }

    if *method == Method::GET && path == "/status" {
        let uptime_ms = u64::try_from(now.saturating_duration_since(core.started).as_millis())
            .unwrap_or(u64::MAX);
        return json_reply(
            200,
            &json!({
                "version": core.id.version,
                "pid": core.pid,
                "uptimeMs": uptime_ms,
                "draining": core.draining(),
                "subscribers": 0,
            }),
        );
    }

    json_reply(404, &json!({ "error": "not found" }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyper::header::{HeaderName, HeaderValue};
    use rstest::rstest;

    fn core(version: &str, build_time: Option<f64>) -> Core {
        Core::new(
            BuildId {
                version: version.to_owned(),
                build_time,
            },
            42,
            Instant::now(),
        )
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        h
    }

    // (server version, server build time, client headers, expected drained)
    #[rstest]
    #[case("v1", Some(1000.0), &[(VERSION_HEADER, "v2"), (BUILD_HEADER, "1001")], true)]
    #[case("v1", Some(1000.0), &[(VERSION_HEADER, "v2"), (BUILD_HEADER, "999")], false)]
    #[case("v1", Some(1000.0), &[(VERSION_HEADER, "v2"), (BUILD_HEADER, "1000")], false)]
    #[case("v1", Some(1000.0), &[(VERSION_HEADER, "v2")], false)]
    #[case("v1", Some(1000.0), &[(VERSION_HEADER, "v2"), (BUILD_HEADER, "soon")], false)]
    #[case("v1", None, &[(VERSION_HEADER, "v2"), (BUILD_HEADER, "1001")], false)]
    #[case("v1.49.0", None, &[(VERSION_HEADER, "v1.54.0")], true)]
    #[case("v1.54.0", None, &[(VERSION_HEADER, "v1.49.0")], false)]
    #[case("v1.54.0", None, &[(VERSION_HEADER, "3870b2a")], false)]
    #[case("v1.54.0", None, &[(VERSION_HEADER, "dev")], false)]
    fn another_build_gets_a_409_and_only_a_newer_one_drains(
        #[case] version: &str,
        #[case] build: Option<f64>,
        #[case] sent: &[(&str, &str)],
        #[case] drained: bool,
    ) {
        let c = core(version, build);
        let r = handle(
            &c,
            &Method::POST,
            "/refresh/top/w1",
            &headers(sent),
            Instant::now(),
        );
        assert_eq!(r.status, 409, "{sent:?}");
        assert_eq!(c.draining(), drained, "{sent:?}");
    }

    #[test]
    fn conflict_body_names_both_builds() {
        let c = core("v1", None);
        let r = handle(
            &c,
            &Method::GET,
            "/status",
            &headers(&[(VERSION_HEADER, "v2")]),
            Instant::now(),
        );
        // compared as values: key order depends on whether a sibling crate turns on serde_json's `preserve_order`
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&r.body).unwrap(),
            serde_json::json!({ "client": "v2", "error": "version mismatch", "server": "v1" })
        );
    }

    #[rstest]
    #[case(&[])]
    #[case(&[(VERSION_HEADER, "v1")])]
    #[case(&[(VERSION_HEADER, "")])]
    fn same_or_unversioned_clients_pass_the_gate(#[case] sent: &[(&str, &str)]) {
        let c = core("v1", None);
        let r = handle(&c, &Method::GET, "/status", &headers(sent), Instant::now());
        assert_eq!(r.status, 200);
    }

    #[test]
    fn status_reports_identity_and_uptime() {
        let started = Instant::now();
        let c = Core::new(
            BuildId {
                version: "v1".to_owned(),
                build_time: None,
            },
            42,
            started,
        );
        let r = handle(
            &c,
            &Method::GET,
            "/status",
            &HeaderMap::new(),
            started + Duration::from_millis(1500),
        );
        assert_eq!(
            r.body,
            r#"{"draining":false,"pid":42,"subscribers":0,"uptimeMs":1500,"version":"v1"}"#
        );
    }

    #[rstest]
    #[case(Method::GET, "/nope")]
    #[case(Method::POST, "/status")]
    fn other_routes_are_404(#[case] method: Method, #[case] path: &str) {
        let c = core("v1", None);
        let r = handle(&c, &method, path, &HeaderMap::new(), Instant::now());
        assert_eq!(
            (r.status, r.body.as_str()),
            (404, r#"{"error":"not found"}"#)
        );
    }

    #[test]
    fn idle_time_counts_from_the_last_request() {
        let t0 = Instant::now();
        let c = Core::new(
            BuildId {
                version: "v1".to_owned(),
                build_time: None,
            },
            1,
            t0,
        );
        assert_eq!(
            c.idle_for(t0 + Duration::from_secs(30)),
            Duration::from_secs(30)
        );
        let reply = handle(
            &c,
            &Method::GET,
            "/status",
            &HeaderMap::new(),
            t0 + Duration::from_secs(30),
        );
        assert_eq!(reply.status, 200);
        assert_eq!(
            c.idle_for(t0 + Duration::from_secs(40)),
            Duration::from_secs(10)
        );
    }
}
