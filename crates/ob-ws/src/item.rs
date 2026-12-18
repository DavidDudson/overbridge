//! The work item id a branch names, read from the repo's `project-management` block with no network (`itemIdOf`).

use ob_config::Json;

const GITHUB_ID_DIGITS: usize = 7;

/// A GitHub `project` of the form `owner/repo`, each part of word characters, `.` and `-`.
#[must_use]
pub fn is_owner_repo(text: &str) -> bool {
    let word = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|found| found.is_ascii_alphanumeric() || matches!(found, '_' | '.' | '-'))
    };

    text.split_once('/')
        .is_some_and(|(owner, repo)| word(owner) && word(repo))
}

/// Whether a GitHub branch template puts `{id}` or `{number}` first or after `/` or `#`, before `-` or the end.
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

/// `123-title`, `feat/123-title`, `fix/#123`, `#123`: the number at the start or after `/` or `#`, then `-` or the end.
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

/// `<KEY>-<n>` for this project's key only, case-insensitively, after the start or a non-alphanumeric.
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

/// Whether `key` is a Jira project key: an uppercase letter, then uppercase letters, digits and `_`.
#[must_use]
pub fn is_jira_key(key: &str) -> bool {
    let mut chars = key.chars();

    chars.next().is_some_and(|first| first.is_ascii_uppercase())
        && chars.all(|found| found.is_ascii_uppercase() || found.is_ascii_digit() || found == '_')
}

/// The work item id in `branch`, or empty when the repo has no provider, the provider's settings are unusable or the branch
/// names no item. `pm` is the resolved config's `projectManagement` block.
#[must_use]
pub fn item_id_of(pm: Option<&Json>, branch: Option<&str>) -> String {
    let (Some(pm), Some(branch)) = (pm, branch.filter(|name| !name.is_empty())) else {
        return String::new();
    };
    let text = |key: &str| pm.get(key).and_then(Json::as_str);
    let project = text("project").unwrap_or_default();
    let found = match text("name") {
        Some("github") => {
            let fine = (is_owner_repo(project)
                || (!project.is_empty() && project.bytes().all(|found| found.is_ascii_digit())))
                && text("branch")
                    .is_none_or(|template| template.is_empty() || template_fits(template));

            fine.then(|| github_id(branch)).flatten()
        }
        Some("jira") => {
            let key = project.to_ascii_uppercase();

            is_jira_key(&key).then(|| jira_id(&key, branch)).flatten()
        }
        _ => None,
    };

    found.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::item_id_of;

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
