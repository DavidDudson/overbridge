//! Output of a requested command, made safe to store and hand back to the agent (src/request-redact.ts).
//!
//! The patterns are the TypeScript ones with JavaScript's meaning kept: a word character, a word boundary and the case folding of the i flag
//! are ASCII, and a space is the JavaScript set (no U+0085, with U+FEFF), so a letter outside ASCII never counts as a word or folds onto one.

use std::sync::LazyLock;

use regex::Regex;

/// The characters JavaScript's space class matches, as the inside of a character class.
const SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

/// An ASCII word boundary.
const EDGE: &str = r"(?-u:\b)";

/// The word matching either case of each ASCII letter.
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

/// The value after a secret's name: a quoted string, or a run up to a space, quote, comma or semicolon.
fn value_pattern() -> String {
    format!(r#""[^"]*"|'[^']*'|[^{SPACE}'",;]+"#)
}

/// A name that says the value is a secret, then the separator and the value; the replacement keeps the name and separator.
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

/// Every pattern the redaction applies.
struct Patterns {
    ansi: Regex,
    control: Regex,
    /// Each secret shape and what replaces it.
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
        ansi: compile(r"\x1b(?:\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])")?,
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
            (named_secret()?, "$1$2***"),
        ],
    })
}

static PATTERNS: LazyLock<Option<Patterns>> = LazyLock::new(build_patterns);

/// What stands in for output when a pattern did not compile: nothing leaves unredacted.
const WITHHELD: &str = "[output withheld: the redaction patterns did not load]";

/// The text with terminal escapes and control characters removed and what looks like a secret blanked: private keys, well-known token shapes, URL
/// credentials, Authorization and Bearer values and the value after a name that says token, secret, password, key or credential. Best effort, by pattern.
pub(crate) fn redact_output(text: &str) -> String {
    let Some(patterns) = PATTERNS.as_ref() else {
        return WITHHELD.to_owned();
    };
    let plain = patterns
        .control
        .replace_all(&patterns.ansi.replace_all(text, ""), "")
        .into_owned();

    patterns.secrets.iter().fold(plain, |out, (pattern, to)| {
        pattern.replace_all(&out, *to).into_owned()
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    use super::redact_output;

    /// What the TypeScript redaction printed for 88 inputs, among them the letters outside ASCII that JavaScript's patterns never fold or count.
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
