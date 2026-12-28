//! Tool refusals seen as a `PostToolUseFailure`, recorded with fixed wording.

use std::sync::LazyLock;

use ob_shellview::js;
use regress::Regex;
use serde_json::{Map, Value};

use crate::classify::bash_class;
use crate::util::{str_field, test};

static USER: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"^(?:the )?user (?:doesn't|does not|didn't) want|^(?:the )?(?:tool use|tool call) was rejected by the user",
        "i",
    )
});
static CLASSIFIER_HEAD: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"^permission[^\n]*\b(?:denied|blocked)\b", "i"));
static CLASSIFIER_WORD: LazyLock<Regex> = LazyLock::new(|| js::re(r"classifier|auto[- ]mode", "i"));
static PERMISSION: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"^permission (?:to use|for)[^\n]*\b(?:denied|not allowed)\b|^(?:denied by|blocked by)[^\n]*\b(?:permission|rule)\b",
        "i",
    )
});

#[derive(Clone, Copy)]
enum Source {
    User,
    Classifier,
    Permission,
}

impl Source {
    const fn name(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Classifier => "classifier",
            Self::Permission => "permission",
        }
    }

    const fn reason(self) -> &'static str {
        match self {
            Self::User => "the user rejected the tool call",
            Self::Classifier => "the permission classifier blocked the tool call",
            Self::Permission => "a permission rule denied the tool call",
        }
    }
}

fn failure_source(error: Option<&str>, interrupt: bool) -> Option<Source> {
    let error = error
        .filter(|error| !error.is_empty() && !interrupt && !error.contains("overbridge guard:"))?;
    let head = js::utf16_prefix(error.trim_start(), 300);

    if test(&USER, &head) {
        Some(Source::User)
    } else if test(&CLASSIFIER_HEAD, &head) && test(&CLASSIFIER_WORD, &head) {
        Some(Source::Classifier)
    } else if test(&PERMISSION, &head) {
        Some(Source::Permission)
    } else {
        None
    }
}

/// The denial record for a failure payload that is a refusal, else `None`.
pub(crate) fn failure_denial(input: &Value, at: u64) -> Option<Value> {
    let source = failure_source(
        str_field(input, "error"),
        input.get("is_interrupt").and_then(Value::as_bool) == Some(true),
    )?;
    let tool = str_field(input, "tool_name")
        .filter(|text| !text.is_empty())
        .unwrap_or("?");
    let lower = tool.to_lowercase();
    let mut record = Map::new();

    record.insert("kind".into(), "denial".into());
    record.insert("at".into(), at.into());
    record.insert("source".into(), source.name().into());
    record.insert("tool".into(), tool.into());
    record.insert(
        "rule".into(),
        format!(
            "{}:{}",
            source.name(),
            if lower.is_empty() { "unknown" } else { &lower }
        )
        .into(),
    );
    record.insert("reason".into(), source.reason().into());

    if tool == "Bash"
        && let Some(command) = str_field(input.get("tool_input").unwrap_or(&Value::Null), "command")
    {
        record.insert("cls".into(), bash_class(command).into());
    }

    Some(Value::Object(record))
}

#[cfg(test)]
mod tests {
    use ob_history::record::Record;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case(
        "The user doesn't want to proceed with this tool use.",
        false,
        Some("user")
    )]
    #[case(
        "Permission to use Bash has been denied. Classifier said no",
        false,
        Some("classifier")
    )]
    #[case("Permission to use Edit was denied", false, Some("permission"))]
    #[case("Blocked by a permission rule", false, Some("permission"))]
    #[case("overbridge guard: nope", false, None)]
    #[case("The user doesn't want to proceed", true, None)]
    #[case("exit 1\ncat: x: Permission denied", false, None)]
    fn source(#[case] error: &str, #[case] interrupt: bool, #[case] want: Option<&str>) {
        assert_eq!(
            failure_source(Some(error), interrupt).map(Source::name),
            want
        );
    }

    #[test]
    fn a_refused_bash_call_records_its_class_never_its_text() {
        let input = json!({"tool_name": "Bash", "tool_input": {"command": "cargo test"}, "error": "The user doesn't want to proceed"});

        assert_eq!(
            failure_denial(&input, 9).unwrap().to_string(),
            r#"{"kind":"denial","at":9,"source":"user","tool":"Bash","rule":"user:bash","reason":"the user rejected the tool call","cls":"test"}"#
        );
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "the reader holds whole numbers as exact floats"
    )]
    fn a_refusal_is_read_back() {
        let input = json!({"tool_name": "Bash", "tool_input": {"command": "cargo test"}, "error": "The user doesn't want to proceed"});
        let line = failure_denial(&input, 9).unwrap().to_string();
        let Ok(Record::Denial(row)) = serde_json::from_str(&line) else {
            panic!("not read as a denial record");
        };

        assert_eq!(row.at, 9.0);
        assert_eq!(
            [&row.source, &row.tool, &row.rule, &row.reason],
            [
                "user",
                "Bash",
                "user:bash",
                "the user rejected the tool call"
            ]
        );
        assert_eq!(row.cls.as_deref(), Some("test"));
    }
}
