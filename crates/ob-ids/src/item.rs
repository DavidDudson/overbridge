//! The shapes of work-item ids.

// arch-allow(bare-primitive): classifies raw text before any id type exists
/// A Jira project key: `^[A-Z][A-Z0-9_]*$`.
#[must_use]
pub fn is_jira_project(key: &str) -> bool {
    let mut chars = key.chars();

    chars.next().is_some_and(|first| first.is_ascii_uppercase())
        && chars.all(|found| found.is_ascii_uppercase() || found.is_ascii_digit() || found == '_')
}

// arch-allow(bare-primitive): classifies raw text before any id type exists
/// A Jira ticket key: `^[A-Z][A-Z0-9_]*-\d+$`.
#[must_use]
pub fn is_project_key(id: &str) -> bool {
    id.rsplit_once('-').is_some_and(|(project, number)| {
        is_jira_project(project)
            && !number.is_empty()
            && number.bytes().all(|found| found.is_ascii_digit())
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{is_jira_project, is_project_key};

    #[rstest]
    #[case::key("ENG-12", true, false)]
    #[case::underscore_and_digit("A_2-1", true, false)]
    #[case::project("ENG", false, true)]
    #[case::number("12", false, false)]
    #[case::lower_case("eng-12", false, false)]
    #[case::no_number("ENG-", false, false)]
    #[case::letters_after("ENG-1a", false, false)]
    #[case::two_dashes("ENG-1-2", false, false)]
    fn tells_a_ticket_from_a_project(#[case] text: &str, #[case] key: bool, #[case] project: bool) {
        assert_eq!(
            (is_project_key(text), is_jira_project(text)),
            (key, project)
        );
    }
}
