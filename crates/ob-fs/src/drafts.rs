//! Comment drafts that wait for the user in Proposals: a PR does not merge past them.

use std::path::Path;

use serde_json::Value;

pub const DRAFT_HOLD: &str = "a drafted comment waits for your approval in Proposals";

/// Where each open holding draft of one batch file would post.
fn places(path: &Path) -> Vec<String> {
    let batch = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());

    batch
        .as_ref()
        .and_then(|batch| batch.get("proposals")?.as_array())
        .into_iter()
        .flatten()
        .filter(|proposal| {
            proposal.pointer("/reply/holds") == Some(&Value::Bool(true))
                && matches!(
                    proposal.get("status").and_then(Value::as_str),
                    Some("pending" | "changed")
                )
        })
        .filter_map(|proposal| Some(proposal.get("file")?.as_str()?.to_owned()))
        .collect()
}

/// Whether workspace `ws` has a drafted comment waiting.
#[must_use]
pub fn has_workspace_draft(meta: &Path, ws: &str) -> bool {
    !places(&meta.join("propose").join(format!("{ws}.json"))).is_empty()
}

/// Whether any workspace has a drafted comment waiting on `slug#number`.
#[must_use]
pub fn has_pr_draft(meta: &Path, slug: &str, number: u64) -> bool {
    let pr = format!("{slug}#{number}");

    std::fs::read_dir(meta.join("propose"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .flat_map(|entry| places(&entry.path()))
        .any(|place| {
            place
                .split(' ')
                .next()
                .is_some_and(|named| named.eq_ignore_ascii_case(&pr))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[rstest::rstest]
    #[case::pending("pending", "o/r#7 a.rs:4", true, (true, true))]
    #[case::not_holding("pending", "o/r#7", false, (false, false))]
    #[case::changed("changed", "o/r#7", true, (true, true))]
    #[case::approved("approved", "o/r#7", true, (false, false))]
    #[case::another_pr("pending", "o/r#70", true, (true, false))]
    fn an_open_draft_holds_its_workspace_and_pr(
        #[case] status: &str,
        #[case] place: &str,
        #[case] holds: bool,
        #[case] want: (bool, bool),
    ) {
        let meta = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(meta.path().join("propose")).unwrap();
        std::fs::write(
            meta.path().join("propose/ws.json"),
            serde_json::json!({"proposals": [{"status": status, "file": place, "reply": {"holds": holds}}]})
                .to_string(),
        )
        .unwrap();

        assert_eq!(
            (
                has_workspace_draft(meta.path(), "ws"),
                has_pr_draft(meta.path(), "o/r", 7)
            ),
            want
        );
    }
}
