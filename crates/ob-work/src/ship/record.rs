//! What `ship prepare` read of the branch, kept for the workspace's step list.

use ob_state::ShipFacts;
use serde_json::Value;

/// The diff's base, as the prepared document names it.
pub(super) fn base_of(document: &Value) -> Option<String> {
    let text = |key: &str| document.get(key).and_then(Value::as_str);

    text("stackBase").map(str::to_owned).or_else(|| {
        let branch = text("baseBranch").or_else(|| text("defaultBranch"))?;

        Some(format!("origin/{branch}"))
    })
}

fn is_doc(path: &str) -> bool {
    path.starts_with("docs/")
        || [".md", ".mdx", ".rst", ".adoc"]
            .iter()
            .any(|end| path.ends_with(end))
}

/// The facts of a prepared document and the paths its branch changed, one per line.
pub(super) fn ship_facts(document: &Value, changed: &str) -> ShipFacts {
    let approvals = document
        .get("approvals")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, on)| on.as_bool() == Some(true))
        .map(|(kind, _)| kind.clone())
        .collect();
    let paths = || changed.lines().filter(|line| !line.is_empty());

    ShipFacts {
        local_review: document.get("localReview").and_then(Value::as_bool) == Some(true),
        approvals,
        code: paths().any(|path| !is_doc(path)),
        docs: paths().any(is_doc),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn the_base_is_the_stack_layer_below_else_the_claimed_or_default_branch() {
        for (document, want) in [
            (json!({"stackBase": "one", "defaultBranch": "main"}), "one"),
            (
                json!({"baseBranch": "parent", "defaultBranch": "main"}),
                "origin/parent",
            ),
            (
                json!({"stackBase": null, "defaultBranch": "main"}),
                "origin/main",
            ),
        ] {
            assert_eq!(base_of(&document).as_deref(), Some(want));
        }
    }

    #[test]
    fn docs_and_code_are_told_apart_and_only_switched_on_kinds_are_kept() {
        let document = json!({"localReview": true, "approvals": {"comments": true, "docs": false}});

        assert_eq!(
            ship_facts(&document, "docs/manual.md\nREADME.md\n"),
            ShipFacts {
                local_review: true,
                approvals: vec!["comments".to_owned()],
                code: false,
                docs: true,
            }
        );
        assert!(ship_facts(&document, "src/lib.rs\n").code);
    }
}
