//! A requested command's output, made safe to store and hand back to the agent.
//!
//! Patterns have JavaScript meaning: word, boundary and i-folding are ASCII, and space is the JavaScript set (no
//! U+0085, with U+FEFF).

use std::sync::LazyLock;

use ob_shellview::{JSON_SECRET, KEY_SHAPES, SECRET_ARG, USER_PASS};
use ob_termtext::strip_ansi_for_redaction;
use regex::Regex;

/// JavaScript's space class, as the inside of a character class.
const SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

const EDGE: &str = r"(?-u:\b)";

pub(crate) fn nocase(word: &str) -> String {
    word.chars()
        .map(|letter| {
            if letter.is_ascii_alphabetic() {
                format!(
                    "[{}{}]",
                    letter.to_ascii_lowercase(),
                    letter.to_ascii_uppercase()
                )
            } else {
                letter.to_string()
            }
        })
        .collect()
}

fn compile(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

/// A quoted string, or a run up to a space, quote, comma or semicolon.
fn value_pattern() -> String {
    format!(r#""[^"]*"|'[^']*'|[^{SPACE}'",;]+"#)
}

/// The replacement keeps the name and separator.
fn named_secret() -> Option<Regex> {
    let words = [
        nocase("token"),
        nocase("secret"),
        format!("{}(?:{})?{}", nocase("passw"), nocase("or"), nocase("d")),
        format!("{}[_-]?{}", nocase("api"), nocase("key")),
        format!("{}[_-]?{}", nocase("private"), nocase("key")),
        nocase("credential"),
        nocase("auth"),
    ]
    .join("|");
    let value = value_pattern();

    compile(&format!(
        "{EDGE}([A-Za-z0-9_.-]{{0,64}}?(?:{words})[A-Za-z0-9_.-]*)([{SPACE}]*[=:][{SPACE}]*)(?:{value})"
    ))
}

/// Vault's token shapes, and the token rows of its two-column tables.
fn vault() -> Option<Regex> {
    compile(
        r"(?m)(^(?:token|token_accessor)[ \t]{2,})[^ \t\r\n]+|(?-u:\b)hv[sbr][.][A-Za-z0-9_-]{16,}",
    )
}

struct Patterns {
    control: Regex,
    secrets: Vec<(Regex, &'static str)>,
}

fn build_patterns() -> Option<Patterns> {
    let key_end = "-----END [A-Z ]*PRIVATE KEY-----";
    let scheme = format!("({EDGE}[A-Za-z][A-Za-z0-9+.-]{{0,15}}://)[^/{SPACE}@'\"]+@");
    let authorization = format!(
        "({}:?[{SPACE}]*)(?:(?:{}|{}|{})[{SPACE}]+)?[^{SPACE}'\"]+",
        nocase("authorization"),
        nocase("bearer"),
        nocase("basic"),
        nocase("token")
    );
    let bearer = format!(
        "{EDGE}({}|{})[{SPACE}]+[A-Za-z0-9._~+/=-]{{8,}}",
        nocase("bearer"),
        nocase("basic")
    );
    let plain = |pattern: &str| compile(&format!("{EDGE}{pattern}"));

    Some(Patterns {
        control: compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]")?,
        secrets: vec![
            (
                compile(&format!(
                    "-----BEGIN [A-Z ]*PRIVATE KEY-----(?s:.)*?(?:{key_end}|\\z)"
                ))?,
                "[private key redacted]",
            ),
            (
                plain("(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}(?-u:\\b)")?,
                "***",
            ),
            (plain("github_pat_[A-Za-z0-9_]{20,}(?-u:\\b)")?, "***"),
            (plain("glpat-[A-Za-z0-9_-]{16,}")?, "***"),
            (plain("sk-[A-Za-z0-9_-]{16,}")?, "***"),
            (plain("xox[abprs]-[A-Za-z0-9-]{10,}")?, "***"),
            (plain("(?:AKIA|ASIA)[0-9A-Z]{16}(?-u:\\b)")?, "***"),
            (
                plain("eyJ[A-Za-z0-9_-]{8,}\\.[A-Za-z0-9_-]{8,}\\.[A-Za-z0-9_-]{8,}")?,
                "***",
            ),
            (compile(&scheme)?, "$1***@"),
            (compile(&authorization)?, "$1***"),
            (compile(&bearer)?, "$1 ***"),
            (plain(KEY_SHAPES)?, "***"),
            (compile(&format!("(?i){JSON_SECRET}"))?, "$1***"),
            (compile(USER_PASS)?, "$1***"),
            (compile(&format!("(?i){SECRET_ARG}"))?, "$1***"),
            (named_secret()?, "$1$2***"),
            (vault()?, "$1***"),
        ],
    })
}

static PATTERNS: LazyLock<Option<Patterns>> = LazyLock::new(build_patterns);

/// Nothing leaves unredacted when a pattern does not compile.
const WITHHELD: &str = "[output withheld: the redaction patterns did not load]";

/// Best effort, by pattern.
///
/// Strips terminal escapes and controls; blanks private keys, known token shapes, URL credentials, Authorization and
/// Bearer values, and values named token, secret, password, key or credential.
pub(crate) fn redact_output(text: &str) -> String {
    let Some(patterns) = PATTERNS.as_ref() else {
        return WITHHELD.to_owned();
    };
    let plain = patterns
        .control
        .replace_all(&strip_ansi_for_redaction(text), "")
        .into_owned();

    patterns.secrets.iter().fold(plain, |out, (pattern, to)| {
        pattern.replace_all(&out, *to).into_owned()
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::Value;

    use super::redact_output;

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
    #[case::vault_row("Key      Value\ntoken    hunter2\n")]
    #[case::vault_accessor("token_accessor    hunter2")]
    #[case::vault_shape("got hvs.hunter2hunter2hunter2")]
    fn leaks_nothing(#[case] text: &str) {
        assert!(
            !redact_output(text).contains("hunter2"),
            "{}",
            redact_output(text)
        );
    }

    #[test]
    fn a_token_split_by_a_colon_colour_code_is_redacted() {
        let text = "ghp_0123456789\x1b[38:2:1:2:3mabcdefghij";

        assert_eq!(redact_output(text), "***");
    }

    #[rstest]
    #[case::escape("\x1bghp_0123456789abcdefghij")]
    #[case::eight_bit_csi("\u{9b}ghp_0123456789abcdefghij")]
    #[case::escape_space("\x1b ghp_0123456789abcdefghij")]
    fn a_token_after_a_stray_introducer_is_redacted(#[case] text: &str) {
        assert_eq!(redact_output(text).trim_start(), "***");
    }

    /// Includes non-ASCII letters that JavaScript's patterns never fold or count.
    #[test]
    fn every_recorded_text_is_redacted_as_typescript_redacted_it() {
        let golden =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/redact.json");
        let cases: Value =
            serde_json::from_str(&std::fs::read_to_string(golden).expect("golden")).expect("json");
        let list = cases.as_array().expect("cases");

        assert_eq!(list.len(), 88);
        for case in list {
            let text = case["text"].as_str().expect("text");

            assert_eq!(
                redact_output(text),
                case["out"].as_str().expect("out"),
                "{text:?}"
            );
        }
    }
}
