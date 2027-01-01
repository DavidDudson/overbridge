//! Which `project-management` blocks the top item can be read with.

use ob_provider_jira_run::TOP;
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

#[rstest]
#[case::with_url(json!({"name": "jira", "project": "eng", "url": "https://j.example"}), Some("ENG"))]
#[case::no_url(json!({"name": "jira", "project": "ENG"}), None)]
fn a_block_needs_a_url(#[case] block: Value, #[case] project: Option<&str>) {
    let settings = (TOP.settings)(&block);

    assert_eq!(
        settings.as_ref().map(|settings| settings.project.as_str()),
        project
    );
}
