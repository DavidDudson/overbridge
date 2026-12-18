//! `POST /watch/expire` and `POST /watch/wake` answered in obd (port of `watchExpireRoute` and `watchWakeRoute` in `src/server.ts`).
//!
//! A webhook hint says a PR changed: `/watch/expire` counts the open-PR list as old so the next refresh reads it again (a failure still serves
//! the last one), and `/watch/wake` makes the next watch tick due now (`watchAt` of `state.json` is moved back a tick, under the state lock).
//! Both answer `{ok: true}`.

use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ob_fs::{LockPolicy, SystemPace};
use ob_gh::PrListKind;
use serde_json::{Value, json};

use crate::files::meta_dir;
use crate::handler::Reply;

/// The path of the expire route.
pub(crate) const EXPIRE: &str = "/watch/expire";

/// The path of the wake route.
pub(crate) const WAKE: &str = "/watch/wake";

/// How often the watch tick runs (`WATCH_TICK_MS` of `src/watch-trigger.ts`).
const WATCH_TICK_MS: u64 = 60_000;

/// The watch wake route.
#[derive(Clone, Debug)]
pub(crate) struct WakeHandle {
    meta: Arc<Path>,
}

impl WakeHandle {
    /// A waker of the watch of the workspaces under `root`.
    #[must_use]
    pub(crate) fn new(root: &Path) -> Self {
        Self {
            meta: Arc::from(meta_dir(root)),
        }
    }
}

/// Move `watchAt` back a tick: `min(watchAt ?? 0, now - WATCH_TICK_MS)`.
fn wake_at(meta: &Path, now: u64) -> Result<(), String> {
    let file: PathBuf = meta.join("state.json");
    let lock = meta.join("state.lock");

    ob_fs::update_json(
        &file,
        (&lock, LockPolicy::default()),
        &SystemPace,
        || json!({ "version": 1, "workspaces": {} }),
        |value: &mut Value| -> Result<(), Infallible> {
            let at = value.get("watchAt").and_then(Value::as_u64).unwrap_or(0);

            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "watchAt".to_owned(),
                    Value::from(at.min(now.saturating_sub(WATCH_TICK_MS))),
                );
            }

            Ok(())
        },
    )
    .map_err(|err| err.to_string())
}

/// Answer `POST /watch/wake`.
pub(crate) async fn wake(handle: &WakeHandle, now: u64) -> Reply {
    let meta = Arc::clone(&handle.meta);

    match tokio::task::spawn_blocking(move || wake_at(&meta, now)).await {
        Ok(Ok(())) => Reply::json(200, &json!({ "ok": true })),
        Ok(Err(why)) => Reply::json(502, &json!({ "error": why })),
        Err(err) => Reply::json(502, &json!({ "error": err.to_string() })),
    }
}

/// Answer `POST /watch/expire` for the open-PR list.
pub(crate) fn expire(list: &crate::prlist_run::PrListHandle) -> Reply {
    list.expire(PrListKind::Prs);

    Reply::json(200, &json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_wake_moves_the_watch_back_a_tick_and_never_forward() {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = meta_dir(dir.path());

        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(
            meta.join("state.json"),
            r#"{"version":1,"workspaces":{},"watchAt":5000000}"#,
        )
        .expect("state");
        let handle = WakeHandle::new(dir.path());
        let first = wake(&handle, 1_000_000).await;
        let read = || -> Value {
            serde_json::from_str(&std::fs::read_to_string(meta.join("state.json")).expect("state"))
                .expect("json")
        };
        let after_first = read()["watchAt"].clone();

        std::fs::write(
            meta.join("state.json"),
            r#"{"version":1,"workspaces":{},"watchAt":10}"#,
        )
        .expect("state");
        wake(&handle, 1_000_000).await;

        assert_eq!(
            (first.status, after_first, read()["watchAt"].clone()),
            (200, json!(940_000), json!(10))
        );
    }
}
