//! Which `project-management` blocks the top item can be read with.

use ob_provider_github_issues_run::TOP;
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

#[rstest]
#[case::with_project(json!({"name": "github", "project": "acme/a"}), Some("acme/a"))]
#[case::no_project(json!({"name": "github"}), None)]
#[case::unfit_template(json!({"name": "github", "project": "acme/a", "branch": "x-{id}"}), None)]
fn a_block_needs_a_project_and_a_usable_template(
    #[case] block: Value,
    #[case] project: Option<&str>,
) {
    let settings = (TOP.settings)(&block);

    assert_eq!(
        settings.as_ref().map(|settings| settings.project.as_str()),
        project
    );
}
