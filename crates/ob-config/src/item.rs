use ob_ids::{RepoSlug, is_jira_project};

use crate::js::Json;

const GITHUB_ID_DIGITS: usize = 7;

#[must_use]
pub fn is_owner_repo(text: &str) -> bool {
    text.parse::<RepoSlug>().is_ok()
}

/// `{id}` or `{number}` must come first or after `/` or `#`, before `-` or the end.
#[must_use]
pub fn template_fits(template: &str) -> bool {
    ["{id}", "{number}"].iter().any(|holder| {
        template.match_indices(holder).any(|(at, _)| {
            let before = template.get(..at).unwrap_or_default();
            let after = template
                .get(at.saturating_add(holder.len())..)
                .unwrap_or_default();

            (before.is_empty() || before.ends_with(['/', '#']))
                && (after.is_empty() || after.starts_with('-'))
        })
    })
}

/// The number is at the start or after `/` or `#`, then `-` or the end.
fn github_id(branch: &str) -> Option<String> {
    let bytes = branch.as_bytes();

    (0..=bytes.len())
        .filter(|start| {
            *start == 0
                || bytes
                    .get(start.saturating_sub(1))
                    .is_some_and(|found| matches!(found, b'/' | b'#'))
        })
        .find_map(|start| {
            let rest = bytes.get(start..)?;
            let digits = rest
                .iter()
                .take_while(|found| found.is_ascii_digit())
                .count();
            let next = rest.get(digits);

            ((1..=GITHUB_ID_DIGITS).contains(&digits) && next.is_none_or(|found| *found == b'-'))
                .then(|| {
                    branch
                        .get(start..start.saturating_add(digits))
                        .map(str::to_owned)
                })
                .flatten()
        })
}

/// This project's key only, case-insensitive, after the start or a non-alphanumeric.
fn jira_id(key: &str, branch: &str) -> Option<String> {
    let bytes = branch.as_bytes();
    let prefix = key.len().saturating_add(1);

    (0..bytes.len())
        .filter(|start| {
            *start == 0
                || bytes
                    .get(start.saturating_sub(1))
                    .is_some_and(|found| !found.is_ascii_alphanumeric())
        })
        .find_map(|start| {
            let name = branch.get(start..start.saturating_add(key.len()))?;
            let after = bytes.get(start.saturating_add(key.len()))?;
            let digits = bytes
                .get(start.saturating_add(prefix)..)?
                .iter()
                .take_while(|found| found.is_ascii_digit())
                .count();

            (name.eq_ignore_ascii_case(key) && *after == b'-' && digits > 0).then(|| {
                branch
                    .get(start..start.saturating_add(prefix).saturating_add(digits))
                    .map(str::to_ascii_uppercase)
            })?
        })
}

/// The tracker a `projectManagement` block names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tracker {
    Github,
    /// The upper-cased project key.
    Jira(String),
}

/// Whether `name` is a tracker `project-management.name` can choose, whatever its other settings.
#[must_use]
pub fn is_tracker_name(name: &str) -> bool {
    matches!(name, "github" | "jira")
}

/// None for another provider, a bad project or a GitHub branch template with no place for the id.
#[must_use]
pub fn tracker(pm: &Json) -> Option<Tracker> {
    let text = |key: &str| pm.get(key).and_then(Json::as_str);
    let project = text("project").unwrap_or_default();

    match text("name") {
        Some("github") => {
            let fine = (is_owner_repo(project)
                || (!project.is_empty() && project.bytes().all(|found| found.is_ascii_digit())))
                && text("branch")
                    .is_none_or(|template| template.is_empty() || template_fits(template));

            fine.then_some(Tracker::Github)
        }
        Some("jira") => {
            let key = project.to_ascii_uppercase();

            is_jira_project(&key).then_some(Tracker::Jira(key))
        }
        _ => None,
    }
}

/// The work item id in `branch`; empty without a provider, with unusable settings or no item.
///
/// `pm` is the `projectManagement` block.
#[must_use]
pub fn item_id_of(pm: Option<&Json>, branch: Option<&str>) -> String {
    let (Some(pm), Some(branch)) = (pm, branch.filter(|name| !name.is_empty())) else {
        return String::new();
    };
    let found = match tracker(pm) {
        Some(Tracker::Github) => github_id(branch),
        Some(Tracker::Jira(key)) => jira_id(&key, branch),
        None => None,
    };

    found.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::{item_id_of, template_fits};

    #[rstest]
    #[case("{number}", true)]
    #[case("{id}-{slug}", true)]
    #[case("feat/{number}-{slug}", true)]
    #[case("fix#{id}", true)]
    #[case("x-{number}", false)]
    #[case("{number}x", false)]
    #[case("feat/{slug}", false)]
    #[case("", false)]
    fn a_template_puts_the_number_where_a_branch_reads_it_back(
        #[case] template: &str,
        #[case] want: bool,
    ) {
        assert_eq!(template_fits(template), want);
    }

    #[rstest]
    #[case::bare_number("123-title", "123")]
    #[case::after_slash("feat/123-title", "123")]
    #[case::hash("fix/#123", "123")]
    #[case::only_the_hash("#7", "7")]
    #[case::eight_digits_are_not_an_id("12345678-title", "")]
    #[case::seven_digits("1234567", "1234567")]
    #[case::number_inside_a_word("v2-fix", "")]
    #[case::second_segment("a/b/45-x", "45")]
    #[case::digits_then_letters("12abc", "")]
    #[case::first_hit_wins("feat/9-x/10-y", "9")]
    #[case::empty("", "")]
    fn github_reads_the_number(#[case] branch: &str, #[case] want: &str) {
        let pm = json!({"name": "github", "project": "acme/widget"});

        assert_eq!(item_id_of(Some(&pm), Some(branch)), want);
    }

    #[rstest]
    #[case::key_in_name("feat/eng-12-title", "ENG-12")]
    #[case::other_project("feat/ops-12-title", "")]
    #[case::start("ENG-3", "ENG-3")]
    #[case::glued_to_letters("preeng-12", "")]
    #[case::after_underscore("x_eng-12", "ENG-12")]
    #[case::no_digits("eng-x", "")]
    #[case::longest_run("eng-1234a", "ENG-1234")]
    #[case::second_candidate("eng-x/ENG-5", "ENG-5")]
    fn jira_reads_its_own_key(#[case] branch: &str, #[case] want: &str) {
        let pm = json!({"name": "jira", "project": "eng"});

        assert_eq!(item_id_of(Some(&pm), Some(branch)), want);
    }

    #[rstest]
    #[case::no_block(None, Some("12-x"))]
    #[case::no_branch(Some(json!({"name": "github", "project": "acme/widget"})), None)]
    #[case::bad_project(Some(json!({"name": "github", "project": "nonsense"})), Some("12-x"))]
    #[case::bad_template(Some(json!({"name": "github", "project": "acme/widget", "branch": "x-{id}"})), Some("12-x"))]
    #[case::bad_jira_key(Some(json!({"name": "jira", "project": "1x"})), Some("1x-12"))]
    #[case::unknown_provider(Some(json!({"name": "linear", "project": "ENG"})), Some("ENG-1"))]
    fn nothing_usable_is_empty(
        #[case] pm: Option<serde_json::Value>,
        #[case] branch: Option<&str>,
    ) {
        assert_eq!(item_id_of(pm.as_ref(), branch), "");
    }

    #[test]
    fn a_fitting_template_and_a_project_number_are_accepted() {
        let pm = json!({"name": "github", "project": "12", "branch": "feat/{number}-{slug}"});

        assert_eq!(item_id_of(Some(&pm), Some("feat/8-x")), "8");
    }
}
