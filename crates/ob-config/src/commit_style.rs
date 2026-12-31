//! `agent.commit-subject` and `agent.attribution`: how an agent words commit subjects and PR titles.

use serde_json::Value;

const PLACEHOLDERS: [&str; 4] = ["type", "scope", "id", "summary"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitStyle {
    pub subject: Option<String>,
    pub attribution: bool,
}

impl Default for CommitStyle {
    fn default() -> Self {
        Self {
            subject: None,
            attribution: true,
        }
    }
}

impl CommitStyle {
    #[must_use]
    pub fn from_config(config: &Value) -> Self {
        Self {
            subject: config
                .pointer("/agent/commitSubject")
                .and_then(Value::as_str)
                .map(str::to_owned),
            attribution: config
                .pointer("/agent/attribution")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        }
    }
}

/// Whether `template` is one line without shell expansion characters, holds `{summary}` and uses no other placeholder than the known four.
pub(crate) fn valid_subject(template: &str) -> bool {
    let mut parts = template.split('{');
    let literal_head = parts.next().is_some_and(|head| !head.contains('}'));
    let known = parts.all(|part| {
        part.split_once('}')
            .is_some_and(|(name, tail)| PLACEHOLDERS.contains(&name) && !tail.contains('}'))
    });

    literal_head
        && known
        && !template.contains(['\n', '\r', '$', '`', '"', '\'', '\\'])
        && template.contains("{summary}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_only_one_line_of_known_placeholders_with_a_summary() {
        let cases = [
            ("{type}({scope}): {id} {summary}", true),
            ("{id}: {summary}", true),
            ("{summary}", true),
            ("{id}", false),
            ("{ticket}: {summary}", false),
            ("{summary} {", false),
            ("} {summary}", false),
            ("{summary}\nmore", false),
            ("$(touch x) {summary}", false),
            ("`id` {summary}", false),
            ("\"{summary}", false),
            ("'{summary}", false),
            ("\\{summary}", false),
        ];
        for (template, valid) in cases {
            assert_eq!(valid_subject(template), valid, "{template:?}");
        }
    }

    #[test]
    fn reads_the_layered_settings() {
        assert_eq!(CommitStyle::from_config(&json!({})), CommitStyle::default());
        assert_eq!(
            CommitStyle::from_config(
                &json!({"agent": {"commitSubject": "{id}: {summary}", "attribution": false}})
            ),
            CommitStyle {
                subject: Some("{id}: {summary}".to_owned()),
                attribution: false,
            }
        );
    }
}
