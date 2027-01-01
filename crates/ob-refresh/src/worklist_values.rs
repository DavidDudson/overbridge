//! `<meta>/values.json`: slow-changing values kept for a TTL.
//!
//! A file or entry that is not a table of `{value, at}` is treated as absent and written over; keys
//! JavaScript lists first (array indexes) keep file order, and a number JavaScript prints differently keeps `serde_json`'s text.

use std::path::{Path, PathBuf};

use ob_proto::gui::LevelMapping;

use serde_json::{Map, Value, json};

use crate::worklist_levels;

/// Entries older than this are dropped on write.
const KEEP_MS: i64 = 90 * 24 * 60 * 60_000;

/// `n` as the JavaScript number the file holds: the nearest double, as a cast would give.
fn js_number(name: i64) -> f64 {
    name.to_string().parse().unwrap_or(f64::NAN)
}

/// The values file of one meta folder.
#[derive(Debug, Clone)]
pub struct Values {
    path: PathBuf,
    forced: bool,
}

impl Values {
    #[must_use]
    pub fn new(meta: &Path) -> Self {
        Self {
            path: meta.join("values.json"),
            forced: false,
        }
    }

    /// The values of a run the user forced: `young` serves none of them.
    #[must_use]
    pub fn forced(self, forced: bool) -> Self {
        Self { forced, ..self }
    }

    /// The user's level mapping, saved in the same folder.
    #[must_use]
    pub fn mapping(&self) -> LevelMapping {
        self.path
            .parent()
            .map_or_else(LevelMapping::default, worklist_levels::read)
    }

    /// The same kind of file, named `name`, in the same folder.
    pub(crate) fn beside(&self, name: &str) -> Self {
        Self {
            path: self.path.with_file_name(name),
            forced: self.forced,
        }
    }

    /// Stores every entry in one write, dropping the ones `keep_ms` old.
    pub(crate) fn store_all(&self, new: Vec<(String, String)>, now: i64, keep_ms: i64) {
        self.write(self.read(), new, now, keep_ms);
    }

    /// The stored entries; none when the file is missing, not JSON, or not a JSON object.
    fn read(&self) -> Map<String, Value> {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return Map::new();
        };

        match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(obj)) => obj,
            _ => Map::new(),
        }
    }

    /// Changes when the signed-in `gh` account does.
    pub fn account_stamp(&self, vars: &dyn Fn(&str) -> Option<String>) -> String {
        let set = |kind: &str| vars(kind).filter(|val| !val.is_empty());

        if let Some(token) = set("GH_TOKEN").or_else(|| set("GITHUB_TOKEN")) {
            return format!("token-{}", crate::bun_hash::token_hash(&token));
        }
        let dir = match set("GH_CONFIG_DIR") {
            Some(data) => PathBuf::from(data),
            None => match (set("XDG_CONFIG_HOME"), set("HOME")) {
                (Some(elem), _) => PathBuf::from(elem).join("gh"),
                (None, Some(home)) => PathBuf::from(home).join(".config").join("gh"),
                (None, None) => return "none".to_owned(),
            },
        };
        let stamp = std::fs::metadata(dir.join("hosts.yml"))
            .and_then(|module| module.modified())
            .ok()
            .and_then(|item| item.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|data| data.as_millis().to_string());

        stamp.unwrap_or_else(|| "none".to_owned())
    }

    /// The stored value while under `ttl_ms` old, else `fetch()`'s result, stored. A failed fetch serves the last stored value of any age.
    pub fn cached(
        &self,
        key: &str,
        ttl_ms: i64,
        now: i64,
        fetch: impl FnOnce() -> Option<String>,
    ) -> Option<String> {
        let stored = match self.read().get(key) {
            Some(Value::Object(err)) => match (err.get("value"), err.get("at")) {
                (Some(Value::String(val)), Some(at)) if at.is_number() => {
                    Some((val.clone(), at.as_f64().unwrap_or(f64::NAN)))
                }
                _ => None,
            },
            _ => None,
        };

        if let Some((value, at)) = &stored
            && is_young(*at, now, ttl_ms)
        {
            return Some(value.clone());
        }
        let Some(value) = fetch() else {
            return stored.map(|(val, _)| val);
        };

        // fetch can take seconds: write over what other processes stored meanwhile, not the snapshot above
        self.store(key, &value, now);

        Some(value)
    }

    /// The stored value while under `ttl_ms` old.
    #[must_use]
    pub fn young(&self, key: &str, ttl_ms: i64, now: i64) -> Option<String> {
        self.young_all(ttl_ms, now)(key)
    }

    /// `young` for many keys, from one read of the file.
    pub(crate) fn young_all(&self, ttl_ms: i64, now: i64) -> impl Fn(&str) -> Option<String> {
        let entries = if self.forced { Map::new() } else { self.read() };

        move |key| {
            let entry = entries.get(key)?;

            is_young(entry.get("at")?.as_f64()?, now, ttl_ms)
                .then(|| entry.get("value")?.as_str().map(str::to_owned))?
        }
    }

    pub(crate) fn stored(&self, key: &str) -> Option<String> {
        self.read()
            .get(key)?
            .get("value")?
            .as_str()
            .map(str::to_owned)
    }

    pub fn store(&self, key: &str, value: &str, now: i64) {
        self.store_all(vec![(key.to_owned(), value.to_owned())], now, KEEP_MS);
    }

    /// A failed write only costs the next caller a fetch.
    fn write(
        &self,
        entries: Map<String, Value>,
        new: Vec<(String, String)>,
        now: i64,
        keep_ms: i64,
    ) {
        // a null entry blocks the write
        if entries.values().any(Value::is_null) {
            return;
        }
        let mut kept = Map::new();

        for (kind, err) in entries {
            let at = err.get("at").and_then(Value::as_f64);

            if at.is_some_and(|at| js_number(now) - at < js_number(keep_ms)) {
                kept.insert(kind, err);
            }
        }
        kept.extend(
            new.into_iter()
                .map(|(key, value)| (key, json!({ "value": value, "at": now }))),
        );
        let Ok(mut text) = serde_json::to_string_pretty(&Value::Object(kept)) else {
            return;
        };

        text.push('\n');

        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).unwrap_or_default();
        }
        drop(ob_fs::write_atomic(&self.path, text.as_bytes()));
    }
}

/// Not due, with a stamp ahead of now by more than the age not trusted.
fn is_young(at: f64, now: i64, ttl_ms: i64) -> bool {
    let (now, ttl) = (js_number(now), js_number(ttl_ms));

    at.is_finite() && now - at < ttl && at - now <= ttl
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn values() -> (tempfile::TempDir, Values) {
        let dir = tempfile::tempdir().unwrap();
        let val = Values::new(dir.path());

        (dir, val)
    }

    fn file(dir: &tempfile::TempDir) -> String {
        std::fs::read_to_string(dir.path().join("values.json")).unwrap()
    }

    #[test]
    fn a_fetched_value_is_stored_in_the_shared_file_format() {
        let (dir, val) = values();

        assert_eq!(
            val.cached("k", 1000, 5000, || Some("me".to_owned())),
            Some("me".to_owned())
        );
        assert_eq!(
            file(&dir),
            "{\n  \"k\": {\n    \"value\": \"me\",\n    \"at\": 5000\n  }\n}\n"
        );
    }

    #[test]
    fn a_young_value_is_served_without_a_fetch() {
        let (dir, val) = values();

        std::fs::write(
            dir.path().join("values.json"),
            r#"{"k":{"value":"old","at":4500}}"#,
        )
        .unwrap();

        assert_eq!(
            val.cached("k", 1000, 5000, || Some("new".to_owned())),
            Some("old".to_owned())
        );
        assert_eq!(file(&dir), r#"{"k":{"value":"old","at":4500}}"#);
    }

    #[test]
    fn a_failed_fetch_serves_the_stale_value_and_a_stale_entry_is_replaced_in_place() {
        let (dir, val) = values();

        std::fs::write(
            dir.path().join("values.json"),
            r#"{"k":{"value":"old","at":1},"z":{"value":"z","at":4999}}"#,
        )
        .unwrap();

        assert_eq!(val.cached("k", 1000, 5000, || None), Some("old".to_owned()));
        assert_eq!(
            val.cached("k", 1000, 5000, || Some("new".to_owned())),
            Some("new".to_owned())
        );
        assert_eq!(
            file(&dir),
            "{\n  \"k\": {\n    \"value\": \"new\",\n    \"at\": 5000\n  },\n  \"z\": {\n    \"value\": \"z\",\n    \"at\": 4999\n  }\n}\n"
        );
    }

    #[test]
    fn entries_past_the_keep_age_are_dropped_on_write() {
        let (dir, val) = values();
        let old = r#"{"gone":{"value":"x","at":1}}"#;

        std::fs::write(dir.path().join("values.json"), old).unwrap();
        val.cached("k", 1000, KEEP_MS + 10, || Some("v".to_owned()));

        assert_eq!(file(&dir).contains("gone"), false);
    }

    #[test]
    fn a_file_that_is_not_a_table_of_entries_is_written_over() {
        let (dir, val) = values();

        std::fs::write(dir.path().join("values.json"), "[1]").unwrap();
        assert_eq!(val.cached("k", 1, 2, || None), None);

        std::fs::write(
            dir.path().join("values.json"),
            r#"{"k":{"value":5,"at":2}}"#,
        )
        .unwrap();
        assert_eq!(
            val.cached("k", 10, 2, || Some("v".to_owned())),
            Some("v".to_owned())
        );
        assert_eq!(
            file(&dir),
            "{\n  \"k\": {\n    \"value\": \"v\",\n    \"at\": 2\n  }\n}\n"
        );
    }

    #[test]
    fn the_account_stamp_is_none_without_a_hosts_file_and_names_a_token_by_bun_hash() {
        let (dir, val) = values();
        let config = dir.path().to_string_lossy().into_owned();
        let with = |vars: Vec<(&'static str, String)>| {
            move |kind: &str| {
                vars.iter()
                    .find(|(name, _)| *name == kind)
                    .map(|(_, val)| val.clone())
            }
        };

        assert_eq!(
            val.account_stamp(&with(vec![("GH_CONFIG_DIR", config.clone())])),
            "none"
        );
        assert_eq!(
            val.account_stamp(&with(vec![
                ("GH_TOKEN", "t".to_owned()),
                ("GH_CONFIG_DIR", config)
            ])),
            "token-gxllnxuy7hbh"
        );
        assert_eq!(
            val.account_stamp(&with(vec![("GITHUB_TOKEN", "t".to_owned())])),
            "token-gxllnxuy7hbh"
        );
        assert_eq!(
            val.account_stamp(&with(vec![
                ("GH_TOKEN", String::new()),
                ("GITHUB_TOKEN", "t".to_owned())
            ])),
            "token-gxllnxuy7hbh"
        );
        assert_eq!(val.account_stamp(&with(vec![])), "none");
    }
}
