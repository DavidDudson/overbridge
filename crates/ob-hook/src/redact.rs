//! Removes terminal escapes and control characters and blanks what looks like a secret.

use std::sync::LazyLock;

use ob_shellview::js::{self, group, replace_with};
use ob_shellview::{JSON_SECRET, KEY_SHAPES, SECRET_ARG, USER_PASS};
use ob_termtext::strip_ansi_for_redaction;
use regress::{Match, Regex};

const VALUE: &str = r#""[^"]*"|'[^']*'|[^\s'",;]+"#;

/// One secret shape and what replaces it; `$1` and `$2` in `to` are the match's groups.
struct Rule {
    re: Regex,
    to: &'static str,
}

static CONTROL: LazyLock<Regex> = LazyLock::new(|| js::re(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]", ""));

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let name = format!(
        r"\b([\w.-]{{0,64}}?(?:token|secret|passw(?:or)?d|api[_-]?key|private[_-]?key|credential|auth)[\w.-]*)(\s*[=:]\s*)(?:{VALUE})"
    );
    let rule = |pattern: &str, flags: &str, to: &'static str| Rule {
        re: js::re(pattern, flags),
        to,
    };

    vec![
        rule(
            r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)",
            "",
            "[private key redacted]",
        ),
        rule(r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b", "", "***"),
        rule(r"\bgithub_pat_[A-Za-z0-9_]{20,}\b", "", "***"),
        rule(r"\bglpat-[\w-]{16,}", "", "***"),
        rule(r"\bsk-[A-Za-z0-9_-]{16,}", "", "***"),
        rule(r"\bxox[abprs]-[A-Za-z0-9-]{10,}", "", "***"),
        rule(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b", "", "***"),
        rule(
            r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
            "",
            "***",
        ),
        rule(r#"(\b[a-z][a-z0-9+.-]{0,15}://)[^/\s@'"]+@"#, "i", "$1***@"),
        rule(
            r#"(authorization:?\s*)(?:(?:bearer|basic|token)\s+)?[^\s'"]+"#,
            "i",
            "$1***",
        ),
        rule(r"\b(bearer|basic)\s+[A-Za-z0-9._~+/=-]{8,}", "i", "$1 ***"),
        rule(&format!(r"\b{KEY_SHAPES}"), "", "***"),
        rule(JSON_SECRET, "i", "$1***"),
        rule(USER_PASS, "", "$1***"),
        rule(SECRET_ARG, "i", "$1***"),
        Rule {
            re: js::re(&name, "i"),
            to: "$1$2***",
        },
    ]
});

fn expand(to: &str, found: &Match, text: &str) -> String {
    let mut out = String::with_capacity(to.len());
    let mut chars = to.chars().peekable();

    while let Some(ch) = chars.next() {
        match (ch, chars.peek().and_then(|duration| duration.to_digit(10))) {
            ('$', Some(group_index)) => {
                chars.next();
                out.push_str(
                    group(found, text, usize::try_from(group_index).unwrap_or(0)).unwrap_or(""),
                );
            }
            _ => out.push(ch),
        }
    }

    out
}

/// `text` made safe to store.
pub(crate) fn redact_output(text: &str) -> String {
    let plain = replace_with(&CONTROL, &strip_ansi_for_redaction(text), true, |_| {
        String::new()
    });

    RULES.iter().fold(plain, |out, rule| {
        replace_with(&rule.re, &out, true, |found| expand(rule.to, found, &out))
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("plain words", "plain words")]
    #[case("run task_test_integration", "run task_test_integration")]
    #[case("\u{1b}[31mred\u{1b}[0m\u{7}x", "redx")]
    #[case("token ghp_abcdefghijklmnopqrstuvwx here", "token *** here")]
    #[case("API_KEY=abc123 next", "API_KEY=*** next")]
    #[case("git clone https://me:pw@host/x", "git clone https://***@host/x")]
    #[case("Authorization: Bearer abcdef12345", "Authorization: ***")]
    #[case(
        "-----BEGIN RSA PRIVATE KEY-----\nabc\n-----END RSA PRIVATE KEY-----",
        "[private key redacted]"
    )]
    fn blanks(#[case] text: &str, #[case] want: &str) {
        assert_eq!(redact_output(text), want);
    }

    #[rstest]
    #[case::colon_colour_code("ghp_0123456789\x1b[38:2:1:2:3mabcdefghij")]
    #[case::eight_bit_csi("ghp_0123456789\u{9b}31mabcdefghij")]
    fn a_token_split_by_a_colour_code_is_redacted(#[case] text: &str) {
        assert_eq!(redact_output(text), "***");
    }

    #[rstest]
    #[case::escape("\x1bghp_0123456789abcdefghij")]
    #[case::eight_bit_csi("\u{9b}ghp_0123456789abcdefghij")]
    #[case::escape_space("\x1b ghp_0123456789abcdefghij")]
    #[case::escape_aws_key("\x1bAKIAIOSFODNN7EXAMPLE")]
    #[case::eight_bit_csi_aws_key("\u{9b}AKIAIOSFODNN7EXAMPLE")]
    fn a_token_after_a_stray_introducer_is_redacted(#[case] text: &str) {
        assert_eq!(redact_output(text).trim_start(), "***");
    }

    #[test]
    fn a_token_after_a_stray_escape_and_punctuation_is_redacted() {
        assert_eq!(redact_output("\x1b(ghp_0123456789abcdefghij"), "(***");
    }

    #[rstest]
    #[case::json(r#"sent {"token": "hunter2"}"#)]
    #[case::user("curl -u bob:hunter2 x")]
    #[case::quoted_user("curl --user 'bob:hunter2' x")]
    #[case::flag("run --token hunter2")]
    #[case::stripe("sk_live_hunter2hunter2hunter2")]
    #[case::npm("npm_hunter2hunter2hunter2")]
    #[case::google("AIzahunter2hunter2hunter2")]
    #[case::escaped_key(r#"curl -d "{\"password\":\"hunter2\"}""#)]
    #[case::escaped_inner_quote(r#"-d "{\"token\":\"ab\\\"hunter2\"}""#)]
    #[case::escaped_twice(r#"-d "{\\\"token\\\":\\\"hunter2\\\"}""#)]
    #[case::array(r#"sent {"tokens": ["hunter2"]}"#)]
    #[case::array_second(r#"sent {"tokens": ["a", "hunter2"]}"#)]
    #[case::escaped_array(r#"-d "{\"tokens\":[\"a\",\"hunter2\"]}""#)]
    #[case::unterminated_json(r#"sent {"token": "hunter2"#)]
    #[case::unterminated_flag(r#"run --token "ab hunter2"#)]
    #[case::spaced_user(r#"curl -u "John Doe:hunter2" x"#)]
    #[case::user_escaped_quote(r#"curl -u "bob:ab\"hunter2" x"#)]
    #[case::private_key_flag("run --private-key hunter2 x")]
    #[case::domain_user(r#"curl -u "CORP\bob:hunter2" x"#)]
    #[case::unterminated_user(r#"curl -u "bob:ab hunter2"#)]
    fn leaks_nothing(#[case] text: &str) {
        assert!(
            !redact_output(text).contains("hunter2"),
            "{}",
            redact_output(text)
        );
    }
}
