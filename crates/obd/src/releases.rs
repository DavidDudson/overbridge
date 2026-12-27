//! The published releases' notes, read in the watch tick and kept in `<meta>/releases.json`, so the window shows them
//! offline.

use std::path::Path;

use ob_fs::{read_json, write_atomic};
use serde_json::{Value, json};

const EVERY_MS: u64 = 6 * 3_600_000;
const RETRY_MS: u64 = 10 * 60_000;

/// The repo these binaries are released from. Prereleases (nightlies) are left out.
const QUERY: &str = r#"query { repository(owner: "DavidDudson", name: "overbridge") { releases(first: 50, orderBy: {field: CREATED_AT, direction: DESC}) { nodes { tagName publishedAt url description isDraft isPrerelease } } } rateLimit { cost remaining resetAt } }"#;

const KEPT: usize = 30;

fn row(node: &Value) -> Option<Value> {
    let flag = |key: &str| node.get(key).and_then(Value::as_bool) == Some(true);
    let text = |key: &str| node.get(key).and_then(Value::as_str);

    (!flag("isDraft") && !flag("isPrerelease")).then_some(())?;
    Some(json!({
        "tag": text("tagName")?,
        "at": text("publishedAt")?,
        "url": text("url")?,
        "body": text("description").unwrap_or_default(),
    }))
}

fn rows(reply: &str) -> Option<Vec<Value>> {
    let reply: Value = serde_json::from_str(reply).ok()?;
    let nodes = reply
        .pointer("/data/repository/releases/nodes")?
        .as_array()?;

    Some(nodes.iter().filter_map(row).take(KEPT).collect())
}

/// `None` when the last try is recent, else whether the read worked. A failed read keeps the stored releases.
pub(crate) fn refresh(meta: &Path, now: u64, run: impl FnOnce(&str) -> String) -> Option<bool> {
    let path = meta.join("releases.json");
    let stored = read_json::<Value>(&path).ok().flatten();
    let number = |key: &str| stored.as_ref()?.get(key)?.as_u64();

    // a failed read leaves `at` behind `tried`
    let wait = if number("at") == number("tried") {
        EVERY_MS
    } else {
        RETRY_MS
    };
    if number("tried").is_some_and(|tried| now.saturating_sub(tried) < wait) {
        return None;
    }

    let found = rows(&run(QUERY));
    let read = found.is_some();
    let (at, releases) = found.map_or_else(
        || {
            let kept = stored
                .as_ref()
                .and_then(|stored| stored.get("releases"))
                .cloned()
                .unwrap_or_else(|| json!([]));

            (number("at").unwrap_or(0), kept)
        },
        |found| (now, Value::Array(found)),
    );
    let body = json!({ "at": at, "tried": now, "releases": releases }).to_string();

    if let Err(err) = write_atomic(&path, body.as_bytes()) {
        tracing::warn!("watch: could not write {}: {err}", path.display());
    }
    Some(read)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const REPLY: &str = r#"{"data":{"repository":{"releases":{"nodes":[
        {"tagName":"v2","publishedAt":"2026-01-02T00:00:00Z","url":"u2","description":"notes","isDraft":false,"isPrerelease":false},
        {"tagName":"v2-nightly","publishedAt":"2026-01-01T00:00:00Z","url":"n","description":"","isDraft":false,"isPrerelease":true}
    ]}}}}"#;

    fn stored(meta: &Path) -> Value {
        read_json(&meta.join("releases.json"))
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    #[test]
    fn a_read_stores_stable_releases_and_waits_before_the_next() {
        let meta = tempfile::tempdir().expect("tempdir");

        assert_eq!(
            refresh(meta.path(), EVERY_MS, |_| REPLY.to_owned()),
            Some(true)
        );
        assert_eq!(refresh(meta.path(), EVERY_MS + 1, |_| String::new()), None);

        assert_eq!(
            stored(meta.path())["releases"],
            json!([{"tag": "v2", "at": "2026-01-02T00:00:00Z", "url": "u2", "body": "notes"}])
        );
    }

    #[test]
    fn a_failed_read_keeps_what_was_stored() {
        let meta = tempfile::tempdir().expect("tempdir");
        refresh(meta.path(), EVERY_MS, |_| REPLY.to_owned());

        assert_eq!(
            refresh(meta.path(), 3 * EVERY_MS, |_| String::new()),
            Some(false)
        );

        let kept = stored(meta.path());
        assert_eq!(kept["at"], json!(EVERY_MS));
        assert_eq!(kept["releases"][0]["tag"], json!("v2"));
        assert_eq!(
            refresh(meta.path(), 3 * EVERY_MS + RETRY_MS, |_| REPLY.to_owned()),
            Some(true)
        );
    }
}
