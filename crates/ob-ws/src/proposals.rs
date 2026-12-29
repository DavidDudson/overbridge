//! The stored proposals of `<meta>/propose/<ws>.json` that still wait on the user.

use std::fs;
use std::path::Path;

use serde_json::{Map, Value};

const KINDS: [&str; 7] = [
    "rules", "docs", "markdown", "comments", "code", "other", "reply",
];

const STATUSES: [&str; 5] = ["pending", "approved", "denied", "changed", "edited"];

fn str_field<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(Value::as_str)
}

fn num_field(obj: &Map<String, Value>, key: &str) -> Option<f64> {
    obj.get(key)
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
}

/// Every field present with the right type, `kind` and `status` known.
fn is_proposal(value: &Value) -> bool {
    let Some(pred) = value.as_object() else {
        return false;
    };
    let known =
        |kind: &str, set: &[&str]| str_field(pred, kind).is_some_and(|name| set.contains(&name));

    num_field(pred, "id").is_some()
        && str_field(pred, "dir").is_some()
        && str_field(pred, "file").is_some()
        && known("kind", &KINDS)
        && str_field(pred, "why").is_some()
        && str_field(pred, "diff").is_some()
        && known("status", &STATUSES)
        && num_field(pred, "rev").is_some()
}

/// The stored proposals still `pending` or `changed`.
///
/// A missing file, invalid JSON or a batch
/// whose `v` is not 1 or whose `proposals` is not an array holds none; a proposal that does not parse is skipped.
#[must_use]
pub fn open_proposals(meta: &Path, ws: &str) -> usize {
    let Some(raw) = fs::read_to_string(meta.join("propose").join(format!("{ws}.json")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return 0;
    };
    let Some(obj) = raw
        .as_object()
        .filter(|opts| num_field(opts, "v") == Some(1.0))
    else {
        return 0;
    };
    obj.get("proposals")
        .and_then(Value::as_array)
        .map_or(0, |list| {
            list.iter()
                .filter(|pred| {
                    is_proposal(pred)
                        && pred
                            .get("status")
                            .and_then(Value::as_str)
                            .is_some_and(|name| name == "pending" || name == "changed")
                })
                .count()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    fn put(meta: &Path, rel: &str, text: &str) {
        let file = meta.join(rel);
        fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        fs::write(file, text).expect("write");
    }

    fn proposal(status: &str) -> Value {
        json!({"id":1,"dir":"/d","file":"f","kind":"docs","why":"w","diff":"d","applied":false,"status":status,"rev":0})
    }

    #[test]
    fn open_proposals_counts_pending_and_changed() {
        let dir = tempfile::tempdir().expect("tmp");
        let mut broken = proposal("pending");
        broken["kind"] = json!("weird");
        let mut no_rev = proposal("pending");
        no_rev.as_object_mut().expect("object").remove("rev");
        let batch = json!({"v":1,"nextId":9,"proposals":[
            proposal("pending"), proposal("changed"), proposal("approved"), proposal("denied"), proposal("edited"), broken, no_rev, 4
        ]});
        put(dir.path(), "propose/w.json", &batch.to_string());
        assert_eq!(open_proposals(dir.path(), "w"), 2);
    }

    #[rstest]
    #[case::wrong_version(r#"{"v":2,"proposals":[]}"#)]
    #[case::no_version(r#"{"proposals":[]}"#)]
    #[case::not_array(r#"{"v":1,"proposals":{}}"#)]
    #[case::corrupt("{")]
    #[case::empty_file("")]
    fn open_proposals_default_is_zero(#[case] text: &str) {
        let dir = tempfile::tempdir().expect("tmp");
        put(dir.path(), "propose/w.json", text);
        assert_eq!(open_proposals(dir.path(), "w"), 0);
        assert_eq!(open_proposals(dir.path(), "missing"), 0);
    }
}
