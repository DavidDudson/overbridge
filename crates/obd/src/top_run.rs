//! `POST /refresh/top/<ws>[?force=1][&async=1]` answered in obd (port of `refreshWs` and `topRoute` in `src/server.ts`).
//!
//! One refresh per workspace within a window, through `ob_cache` under the key `top:<ws>` (60 s, stale up to 10 min after a failure, 4
//! at a time, and a cache file older than the TTL is refreshed even when the entry is young). The refresh is the native
//! `overbridge top refresh --ws <ws> [--force]`, run as a bounded child (120 s) that writes `<meta>/top/<ws>.json`; `top:<ws>` is published
//! once it has. The reply is `{ws, served, error?}`, 202 `{queued: ws}` under `async=1`, 400 for a name that does not decode, 404 for no such
//! workspace and 502 `{error}` when the refresh failed and there is nothing to serve.
//! Differences from TS: the child reads GitHub itself (no prefetched PR batch), while the gate is paused and the refresh is not
//! forced no child runs and the failure serves the last cache, and a rate limit the child meets does not feed the gate.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_cache::{Cache, GetOptions, Options, Served};
use ob_gh::RateGate;
use serde_json::{Map, Value, json};

use crate::events::Events;
use crate::export_run::ob_program;
use crate::files::meta_dir;
use crate::handler::Reply;

/// The path prefix of the route.
pub(crate) const ROUTE_PREFIX: &str = "/refresh/top/";

const TTL_MS: i64 = 60_000;
const STALE_MS: i64 = 10 * 60_000;

/// Refreshes running at once, across workspaces.
const IN_FLIGHT: usize = 4;

/// How long one refresh may run before it is killed.
const CHILD_LIMIT: Duration = Duration::from_secs(120);

struct Inner {
    root: PathBuf,
    gate: Arc<RateGate>,
    cache: Cache<i64>,
    program: OsString,
}

/// The top refresher.
#[derive(Clone)]
pub(crate) struct TopHandle {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for TopHandle {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("TopHandle").finish_non_exhaustive()
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

impl TopHandle {
    /// A refresher of the workspaces under `root`, running `program` (the `ob` binary) behind `gate`.
    #[must_use]
    pub(crate) fn new(root: &Path, gate: Arc<RateGate>, program: OsString) -> Self {
        Self {
            inner: Arc::new(Inner {
                root: root.to_path_buf(),
                gate,
                cache: Cache::new(Options {
                    max_in_flight: IN_FLIGHT,
                    ..Options::default()
                }),
                program,
            }),
        }
    }

    /// The root this refresher serves.
    #[must_use]
    pub(crate) fn root(&self) -> &Path {
        &self.inner.root
    }

    /// Age of the workspace's top cache file in ms (`i64::MAX` when there is none).
    #[must_use]
    pub(crate) fn age_ms(&self, ws: &str) -> i64 {
        file_age_ms(&self.inner.root, ws)
    }

    /// The refresher with the `ob` binary the daemon finds.
    #[must_use]
    pub(crate) fn live(root: &Path, gate: Arc<RateGate>) -> Self {
        Self::new(root, gate, ob_program())
    }
}

/// The workspace a path names: `/refresh/top/<name>`, percent-decoded.
fn name_of(path: &str) -> Option<Result<String, ()>> {
    let rest = path.strip_prefix(ROUTE_PREFIX)?;

    if rest.is_empty() || rest.contains('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(rest.len());
    let mut chars = rest.bytes();

    while let Some(byte) = chars.next() {
        if byte != b'%' {
            bytes.push(byte);

            continue;
        }
        let pair = [chars.next(), chars.next()];
        let hex = pair
            .iter()
            .map(|digit| digit.and_then(|raw| char::from(raw).to_digit(16)))
            .collect::<Option<Vec<u32>>>();
        let Some(&[high, low]) = hex.as_deref() else {
            return Some(Err(()));
        };
        let Ok(decoded) = u8::try_from(high.saturating_mul(16).saturating_add(low)) else {
            return Some(Err(()));
        };

        bytes.push(decoded);
    }

    Some(String::from_utf8(bytes).map_err(|_bad| ()))
}

/// `NAME_RE`: `/^[A-Za-z0-9][A-Za-z0-9._-]*$/`.
fn is_name(text: &str) -> bool {
    let mut chars = text.chars();

    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && chars.all(|next| next.is_ascii_alphanumeric() || matches!(next, '.' | '_' | '-'))
}

fn exists(root: &Path, ws: &str) -> bool {
    std::fs::read_to_string(meta_dir(root).join("state.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .is_some_and(|state| {
            state
                .get("workspaces")
                .and_then(|all| all.get(ws))
                .is_some()
        })
}

fn file_age_ms(root: &Path, ws: &str) -> i64 {
    std::fs::metadata(meta_dir(root).join("top").join(format!("{ws}.json")))
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .map_or(i64::MAX, |at| now_ms().saturating_sub(at))
}

impl Inner {
    async fn refresh(self: Arc<Self>, ws: String, force: bool) -> Result<i64, String> {
        if !force && let Some(why) = self.gate.message() {
            return Err(why);
        }
        let mut cmd = tokio::process::Command::new(&self.program);

        cmd.args(["top", "refresh", "--ws", &ws])
            .env("OVERBRIDGE_ROOT", &self.root)
            .env("OVERBRIDGE_CALLER", "daemon")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        if force {
            cmd.arg("--force");
        }
        let child = cmd
            .spawn()
            .map_err(|err| format!("could not start {}: {err}", self.program.to_string_lossy()))?;
        let out = tokio::time::timeout(CHILD_LIMIT, child.wait_with_output())
            .await
            .map_err(|_late| {
                format!(
                    "refresh of {ws} timed out after {} s",
                    CHILD_LIMIT.as_secs()
                )
            })?
            .map_err(|err| format!("refresh of {ws} could not finish: {err}"))?;

        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);

            return Err(stderr
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .map_or_else(|| format!("refresh failed: {}", out.status), str::to_owned));
        }
        Ok(now_ms())
    }
}

fn served_body(ws: &str, served: Served, error: Option<String>) -> Value {
    let mut out = Map::new();

    out.insert("ws".to_owned(), Value::from(ws));
    out.insert("served".to_owned(), Value::from(served_name(served)));
    if let Some(text) = error {
        out.insert("error".to_owned(), Value::from(text));
    }

    Value::Object(out)
}

const fn served_name(served: Served) -> &'static str {
    match served {
        Served::Hit => "hit",
        Served::Stale => "stale",
        Served::Fresh => "fresh",
        Served::Shared => "shared",
    }
}

/// `?force=1` and `?async=1`.
fn flag(query: Option<&str>, key: &str) -> bool {
    query.is_some_and(|text| {
        text.split('&')
            .find_map(|part| part.strip_prefix(key)?.strip_prefix('='))
            .is_some_and(|value| value == "1")
    })
}

/// `?async=1`: answer at once and let the refresh run.
#[must_use]
pub(crate) fn is_async(query: Option<&str>) -> bool {
    flag(query, "async")
}

/// Answer one `POST /refresh/top/<ws>`.
pub(crate) async fn answer(
    handle: &TopHandle,
    events: &Events,
    path: &str,
    query: Option<&str>,
) -> Option<Reply> {
    let Ok(ws) = name_of(path)? else {
        return Some(Reply::json(400, &json!({ "error": "bad workspace name" })));
    };
    let inner = &handle.inner;

    if !is_name(&ws) || !exists(&inner.root, &ws) {
        return Some(Reply::json(
            404,
            &json!({ "error": format!("no workspace {ws}") }),
        ));
    }
    // a forced refresh goes past a pause once, to learn whether the limit is still on
    let force = flag(query, "force") && inner.gate.allow_forced();
    let key = format!("top:{ws}");
    let mut opts = GetOptions::new(TTL_MS, STALE_MS);

    if force {
        opts = opts.force();
    }
    if file_age_ms(&inner.root, &ws) >= TTL_MS {
        opts = opts.expired();
    }
    let me = Arc::clone(inner);
    let fetch_ws = ws.clone();
    let fetch = move || -> std::pin::Pin<Box<dyn Future<Output = Result<i64, String>> + Send>> {
        Box::pin(me.refresh(fetch_ws, force))
    };

    Some(match inner.cache.get(&key, fetch, opts).await {
        Ok(got) => {
            // the cache file is written by now, so a pane that reads it on this event sees the new value
            if got.served == Served::Fresh {
                events.publish(&key);
            }

            Reply::json(200, &served_body(&ws, got.served, got.error))
        }
        Err(err) => Reply::json(502, &json!({ "error": err.0 })),
    })
}

#[cfg(test)]
mod tests {
    use ob_gh::system_clock;

    use super::*;

    fn handle(root: &Path, program: &str) -> TopHandle {
        TopHandle::new(
            root,
            Arc::new(RateGate::new(system_clock())),
            OsString::from(program),
        )
    }

    fn root_with(workspace: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = meta_dir(dir.path());

        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(
            meta.join("state.json"),
            json!({ "version": 1, "workspaces": { workspace: {} } }).to_string(),
        )
        .expect("state");
        // the cache file a refresh writes: a young one keeps the entry from counting as expired
        std::fs::create_dir_all(meta.join("top")).expect("top");
        std::fs::write(meta.join("top").join(format!("{workspace}.json")), "{}").expect("cache");

        dir
    }

    async fn post(refresher: &TopHandle, path: &str, query: Option<&str>) -> (u16, Value) {
        let got = answer(refresher, &Events::default(), path, query).await;

        got.map_or((0, Value::Null), |reply| {
            (
                reply.status,
                serde_json::from_str(&reply.body).unwrap_or_default(),
            )
        })
    }

    #[tokio::test]
    async fn a_bad_or_unknown_workspace_is_refused() {
        let dir = root_with("w1");
        let refresher = handle(dir.path(), "true");

        assert_eq!(
            [
                post(&refresher, "/refresh/top/%zz", None).await,
                post(&refresher, "/refresh/top/-x", None).await,
                post(&refresher, "/refresh/top/w2", None).await,
            ],
            [
                (400, json!({ "error": "bad workspace name" })),
                (404, json!({ "error": "no workspace -x" })),
                (404, json!({ "error": "no workspace w2" })),
            ]
        );
    }

    #[tokio::test]
    async fn a_refresh_runs_once_per_window_and_a_failure_is_a_502() {
        let dir = root_with("w1");
        let first = post(&handle(dir.path(), "true"), "/refresh/top/w1", None).await;
        let refresher = handle(dir.path(), "true");
        let again = (
            post(&refresher, "/refresh/top/w1", None).await,
            post(&refresher, "/refresh/top/w1", None).await,
        );
        let failing = post(&handle(dir.path(), "false"), "/refresh/top/w1", None).await;

        assert_eq!(first, (200, json!({ "ws": "w1", "served": "fresh" })));
        assert_eq!(
            again,
            (
                (200, json!({ "ws": "w1", "served": "fresh" })),
                (200, json!({ "ws": "w1", "served": "hit" }))
            )
        );
        assert_eq!(failing.0, 502);
    }
}
