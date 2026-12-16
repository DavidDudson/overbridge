//! `<meta>/values.json`: slow-changing values kept for a TTL, the twin of `src/value-cache.ts`.
//!
//! The file is shared with TypeScript, so a shape this does not read the way TypeScript does is
//! [`Fail::Unsupported`] and the refresh is left to it.

#![expect(
    clippy::cast_precision_loss,
    clippy::suboptimal_flops,
    reason = "the file holds JavaScript numbers, and these reproduce their arithmetic"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Map, Value, json};

use crate::worklist_board::Fail;

/// Entries older than this are dropped on write: `KEEP_MS`.
const KEEP_MS: i64 = 90 * 24 * 60 * 60_000;

static TEMP: AtomicU32 = AtomicU32::new(0);

/// The values file of one meta folder.
#[derive(Debug, Clone)]
pub struct Values {
    path: PathBuf,
}

impl Values {
    pub fn new(meta: &Path) -> Self {
        Self {
            path: meta.join("values.json"),
        }
    }

    /// `read`: the stored entries; none when the file is missing or not JSON.
    fn read(&self) -> Result<Map<String, Value>, Fail> {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return Ok(Map::new());
        };

        match serde_json::from_str::<Value>(&text) {
            Err(_) => Ok(Map::new()),
            Ok(Value::Object(o)) => Ok(o),
            Ok(_) => Err(Fail::Unsupported),
        }
    }

    /// `ghAccountStamp`: changes when the signed-in `gh` account does.
    pub fn account_stamp(&self, vars: &dyn Fn(&str) -> Option<String>) -> Result<String, Fail> {
        let set = |k: &str| vars(k).filter(|v| !v.is_empty());

        // a token is named by Bun's hash, which this does not compute
        if set("GH_TOKEN").or_else(|| set("GITHUB_TOKEN")).is_some() {
            return Err(Fail::Unsupported);
        }
        let dir = match set("GH_CONFIG_DIR") {
            Some(d) => PathBuf::from(d),
            None => match set("XDG_CONFIG_HOME") {
                Some(x) => PathBuf::from(x).join("gh"),
                None => PathBuf::from(set("HOME").ok_or(Fail::Unsupported)?)
                    .join(".config")
                    .join("gh"),
            },
        };
        let stamp = std::fs::metadata(dir.join("hosts.yml"))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| {
                #[expect(
                    clippy::cast_precision_loss,
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "mtimeMs is a double: this reproduces its arithmetic, then truncates"
                )]
                let ms = (d.as_secs() as f64 * 1000.0 + f64::from(d.subsec_nanos()) / 1e6).trunc()
                    as u64;
                ms.to_string()
            });

        Ok(stamp.unwrap_or_else(|| "none".to_owned()))
    }

    /// `cachedValue`: the stored value while under `ttl_ms` old, else `fetch()`'s result, stored. A failed fetch serves the
    /// last stored value of any age.
    pub fn cached(
        &self,
        key: &str,
        ttl_ms: i64,
        now: i64,
        fetch: impl FnOnce() -> Option<String>,
    ) -> Result<Option<String>, Fail> {
        let entries = self.read()?;

        if entries.keys().any(|k| is_index(k)) {
            return Err(Fail::Unsupported);
        }
        let stored = match entries.get(key) {
            None => None,
            Some(Value::Object(e)) => match (e.get("value"), e.get("at")) {
                (Some(Value::String(v)), Some(at)) if at.is_number() => {
                    Some((v.clone(), at.as_f64().unwrap_or(f64::NAN)))
                }
                _ => return Err(Fail::Unsupported),
            },
            Some(_) => return Err(Fail::Unsupported),
        };

        if let Some((value, at)) = &stored
            && is_young(*at, now, ttl_ms)
        {
            return Ok(Some(value.clone()));
        }
        let Some(value) = fetch() else {
            return Ok(stored.map(|(v, _)| v));
        };

        // fetch can take seconds: write over what other processes stored meanwhile, not the snapshot above
        let fresh = self.read()?;

        self.write(fresh, key, &value, now)?;

        Ok(Some(value))
    }

    /// The write half of `cachedValue`: a failure only costs the next caller a fetch.
    fn write(
        &self,
        entries: Map<String, Value>,
        key: &str,
        value: &str,
        now: i64,
    ) -> Result<(), Fail> {
        // TypeScript's filter throws on a null entry, which its try/catch swallows: nothing is written
        if entries.values().any(Value::is_null) {
            return Ok(());
        }
        let mut kept = Map::new();

        for (k, e) in entries {
            if has_float(&e) {
                return Err(Fail::Unsupported);
            }
            let at = e.get("at").and_then(Value::as_f64);

            if at.is_some_and(|at| (now as f64) - at < KEEP_MS as f64) {
                kept.insert(k, e);
            }
        }
        kept.insert(key.to_owned(), json!({ "value": value, "at": now }));
        let Ok(mut text) = serde_json::to_string_pretty(&Value::Object(kept)) else {
            return Ok(());
        };

        text.push('\n');

        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).unwrap_or_default();
        }
        let tmp = self.path.with_extension(format!(
            "json.{}.{}.tmp",
            std::process::id(),
            TEMP.fetch_add(1, Ordering::Relaxed)
        ));

        if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &self.path).is_err() {
            std::fs::remove_file(&tmp).unwrap_or_default();
        }

        Ok(())
    }
}

/// `isYoung`: not due, with a stamp ahead of now by more than the age not trusted.
fn is_young(at: f64, now: i64, ttl_ms: i64) -> bool {
    let (now, ttl) = (now as f64, ttl_ms as f64);

    at.is_finite() && now - at < ttl && at - now <= ttl
}

/// A key JavaScript lists before the others (an array index).
fn is_index(k: &str) -> bool {
    !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()) && (k == "0" || !k.starts_with('0'))
}

/// A number that JavaScript would print differently from `serde_json`.
fn has_float(v: &Value) -> bool {
    match v {
        Value::Number(n) => !(n.is_i64() || n.is_u64()),
        Value::Array(a) => a.iter().any(has_float),
        Value::Object(o) => o.values().any(has_float),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn values() -> (tempfile::TempDir, Values) {
        let dir = tempfile::tempdir().unwrap();
        let v = Values::new(dir.path());

        (dir, v)
    }

    fn file(dir: &tempfile::TempDir) -> String {
        std::fs::read_to_string(dir.path().join("values.json")).unwrap()
    }

    #[test]
    fn a_fetched_value_is_stored_in_the_shared_file_format() {
        let (dir, v) = values();

        assert_eq!(
            v.cached("k", 1000, 5000, || Some("me".to_owned())),
            Ok(Some("me".to_owned()))
        );
        assert_eq!(
            file(&dir),
            "{\n  \"k\": {\n    \"value\": \"me\",\n    \"at\": 5000\n  }\n}\n"
        );
    }

    #[test]
    fn a_young_value_is_served_without_a_fetch() {
        let (dir, v) = values();

        std::fs::write(
            dir.path().join("values.json"),
            r#"{"k":{"value":"old","at":4500}}"#,
        )
        .unwrap();

        assert_eq!(
            v.cached("k", 1000, 5000, || Some("new".to_owned())),
            Ok(Some("old".to_owned()))
        );
        assert_eq!(file(&dir), r#"{"k":{"value":"old","at":4500}}"#);
    }

    #[test]
    fn a_failed_fetch_serves_the_stale_value_and_a_stale_entry_is_replaced_in_place() {
        let (dir, v) = values();

        std::fs::write(
            dir.path().join("values.json"),
            r#"{"k":{"value":"old","at":1},"z":{"value":"z","at":4999}}"#,
        )
        .unwrap();

        assert_eq!(
            v.cached("k", 1000, 5000, || None),
            Ok(Some("old".to_owned()))
        );
        assert_eq!(
            v.cached("k", 1000, 5000, || Some("new".to_owned())),
            Ok(Some("new".to_owned()))
        );
        assert_eq!(
            file(&dir),
            "{\n  \"k\": {\n    \"value\": \"new\",\n    \"at\": 5000\n  },\n  \"z\": {\n    \"value\": \"z\",\n    \"at\": 4999\n  }\n}\n"
        );
    }

    #[test]
    fn entries_past_the_keep_age_are_dropped_on_write() {
        let (dir, v) = values();
        let old = r#"{"gone":{"value":"x","at":1}}"#;

        std::fs::write(dir.path().join("values.json"), old).unwrap();
        v.cached("k", 1000, KEEP_MS + 10, || Some("v".to_owned()))
            .unwrap();

        assert_eq!(file(&dir).contains("gone"), false);
    }

    #[test]
    fn a_file_that_is_not_an_object_is_left_to_typescript() {
        let (dir, v) = values();

        std::fs::write(dir.path().join("values.json"), "[1]").unwrap();

        assert_eq!(v.cached("k", 1, 2, || None), Err(Fail::Unsupported));
    }

    #[test]
    fn the_account_stamp_is_none_without_a_hosts_file_and_a_token_is_left_to_typescript() {
        let (dir, v) = values();
        let config = dir.path().to_string_lossy().into_owned();
        let with = |vars: Vec<(&'static str, String)>| {
            move |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone())
        };

        assert_eq!(
            v.account_stamp(&with(vec![("GH_CONFIG_DIR", config.clone())])),
            Ok("none".to_owned())
        );
        assert_eq!(
            v.account_stamp(&with(vec![
                ("GH_TOKEN", "t".to_owned()),
                ("GH_CONFIG_DIR", config)
            ])),
            Err(Fail::Unsupported)
        );
    }
}
