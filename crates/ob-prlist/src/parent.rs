//! A PR left behind on the branch of a stack parent that already merged.

use serde_json::{Map, Value};

/// The merged PR whose head is `node`'s base.
///
/// Nothing carries its changes further until it is retargeted. A branch that is protected, has rules, moved since that merge or merged somewhere but the default branch is still in use.
#[must_use]
pub fn merged_parent(node: &Map<String, Value>) -> Option<u64> {
    let text = |from: &Value, pointer: &str| from.pointer(pointer)?.as_str().map(str::to_owned);
    let trunk = text(node.get("repository")?, "/defaultBranchRef/name")?;
    let branch = node.get("baseRef")?;
    let parent = branch.pointer("/associatedPullRequests/nodes/0")?;
    let guarded = branch
        .get("branchProtectionRule")
        .is_some_and(|rule| !rule.is_null())
        || branch.pointer("/rules/totalCount").and_then(Value::as_u64) != Some(0);
    let stranded = !guarded
        && node.get("baseRefName")?.as_str()? != trunk
        && text(parent, "/state")? == "MERGED"
        && text(parent, "/baseRefName")? == trunk
        && text(parent, "/headRefOid")? == text(branch, "/target/oid")?;

    parent.get("number")?.as_u64().filter(|_| stranded)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::merged_parent;

    fn stranded() -> Value {
        json!({
            "baseRefName": "parent",
            "repository": { "defaultBranchRef": { "name": "main" } },
            "baseRef": {
                "target": { "oid": "aaa" },
                "branchProtectionRule": null,
                "rules": { "totalCount": 0 },
                "associatedPullRequests": { "nodes": [
                    { "number": 3100, "state": "MERGED", "baseRefName": "main", "headRefOid": "aaa" }
                ] },
            },
        })
    }

    #[rstest::rstest]
    #[case::merged_parent("/baseRefName", json!("parent"), Some(3100))]
    #[case::default_base("/baseRefName", json!("main"), None)]
    #[case::open_parent("/baseRef/associatedPullRequests/nodes/0/state", json!("OPEN"), None)]
    #[case::parent_into_release("/baseRef/associatedPullRequests/nodes/0/baseRefName", json!("release"), None)]
    #[case::branch_moved_on("/baseRef/target/oid", json!("bbb"), None)]
    #[case::protected_branch("/baseRef/branchProtectionRule", json!({ "id": "r" }), None)]
    #[case::ruled_branch("/baseRef/rules/totalCount", json!(1), None)]
    fn only_a_dead_parent_branch_strands_a_pr(
        #[case] at: &str,
        #[case] value: Value,
        #[case] expected: Option<u64>,
    ) {
        let mut node = stranded();
        *node.pointer_mut(at).expect("a field of the node") = value;

        assert_eq!(node.as_object().and_then(merged_parent), expected);
    }
}
