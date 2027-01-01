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
