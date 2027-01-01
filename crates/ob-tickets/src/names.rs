//! Names: label lists and name templates.

use serde_json::Value;

use crate::is_digits;

/// The names of a label list: plain strings, or objects with a `name`.
#[must_use]
pub fn labels_of(labels: Option<&Value>) -> Vec<String> {
    labels
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|label| label.as_str().or_else(|| label.get("name")?.as_str()))
        .map(str::to_owned)
        .collect()
}

// arch-allow(bare-primitive): reads raw id text
/// The digits that end `id` (before any trailing whitespace), else `id` itself.
#[must_use]
pub fn trailing_number(id: &str) -> &str {
    let trimmed = id.trim_end();
    let start = trimmed
        .rfind(|found: char| !found.is_ascii_digit())
        .map_or(0, |at| at.saturating_add(1));

    trimmed
        .get(start..)
        .filter(|digits| is_digits(digits))
        .unwrap_or(id)
}

/// The most characters a slug of an item title takes in a name.
pub const SLUG_MAX: usize = 40;

// arch-allow(bare-primitive): titles are raw text
/// Lowercase, hyphen-separated slug of `text`, at most `max` characters, never ending in a hyphen.
#[must_use]
pub fn slug(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut gap = false;

    for found in text.to_lowercase().chars() {
        if found.is_ascii_lowercase() || found.is_ascii_digit() {
            if gap && !out.is_empty() {
                out.push('-');
            }
            gap = false;
            out.push(found);
        } else {
            gap = true;
        }
    }
    let mut cut: String = out.chars().take(max).collect();

    while cut.ends_with('-') {
        cut.pop();
    }

    cut
}

// arch-allow(bare-primitive): templates are raw text
/// Fill `{name}` placeholders (lowercase letters only) from `vars`; a name with no value stays as written.
#[must_use]
pub fn render(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = template;

    while let Some((before, tail)) = rest.find('{').and_then(|open| rest.split_at_checked(open)) {
        out.push_str(before);
        let after_brace = tail.strip_prefix('{').unwrap_or_default();
        let named = after_brace.split_once('}').filter(|(name, _)| {
            !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_lowercase())
        });
        let Some((name, after)) = named else {
            out.push('{');
            rest = after_brace;
            continue;
        };

        if let Some((_, value)) = vars.iter().find(|(label, _)| *label == name) {
            out.push_str(value);
        } else {
            out.push('{');
            out.push_str(name);
            out.push('}');
        }
        rest = after;
    }
    out.push_str(rest);

    out
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;
    use crate::{Style, Tickets};

    const STYLE: Style = Style {
        normalize: |project, id| format!("{project}-{id}"),
        workspace: String::new,
        next_workspace: || None,
    };

    #[rstest]
    #[case(Some("Add a retry: to Login!"), "app-add-a-retry-to-login")]
    #[case(
        Some("Rewrite the whole of the settings screen so it loads"),
        "app-rewrite-the-whole-of-the-settings-screen"
    )]
    #[case(Some("日本語"), "app-ENG-5")]
    #[case(None, "app-ENG-5")]
    fn names_a_workspace_from_the_title(#[case] title: Option<&str>, #[case] name: &str) {
        let tickets = Tickets::new(STYLE, "ENG", None);

        let template = ["{repo}-{titl", "e}"].concat();

        assert_eq!(
            tickets.workspace_name("5", "app", Some(&template), title),
            name
        );
    }

    #[rstest]
    #[case("ENG-123", "123")]
    #[case("42  ", "42")]
    #[case("ENG", "ENG")]
    #[case("", "")]
    fn takes_the_trailing_number(#[case] id: &str, #[case] number: &str) {
        assert_eq!(trailing_number(id), number);
    }

    #[rstest]
    #[case("gh-{repo}-{number}", "gh-web-7")]
    #[case("{type}/{number}", "{type}/7")]
    #[case("{Repo}{number", "{Repo}{number")]
    #[case("{{number}}", "{7}")]
    fn fills_known_placeholders(#[case] template: &str, #[case] filled: &str) {
        assert_eq!(
            render(template, &[("repo", "web"), ("number", "7")]),
            filled
        );
    }
}
