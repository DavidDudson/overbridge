//! Blanks what looks like a secret.

use std::sync::LazyLock;

use regress::{Match, Regex};

use crate::js::{self, group, replace_with, trim, utf16_prefix};

const REDACTED_MAX_CHARS: usize = 500;

const SECRET_FLAG: &str = r"--?[\w-]*(?:token|secret|passw|key|auth|cred)[\w-]*";
const VALUE: &str = r#""(?:[^"\\]|\\.)*"|'[^']*'|[^\s'"]+"#;

macro_rules! key_shapes {
    () => {
        r"(?:(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{10,}|npm_[A-Za-z0-9]{16,}|AIza[A-Za-z0-9_-]{16,})"
    };
}

macro_rules! json_string {
    () => {
        r#""(?:[^"\\]|\\.)*"|'[^']*'|\\"(?:\\\\(?:\\"|\\\\|[^\\\r\n])|\\[^"\\\r\n]|[^\\"\r\n])*\\"|(?:\\+["']|")[^\r\n]*"#
    };
}

pub const KEY_SHAPES: &str = key_shapes!();
pub const JSON_SECRET: &str = concat!(
    r#"(["'][\w.-]*(?:token|secret|passw|api[_-]?key|private[_-]?key|credential)[\w.-]*\\*["']\s*:\s*)"#,
    r"(?:\[(?:",
    json_string!(),
    r#"|[^\s,\[\]{}'"\\]|[\s,])*\]?|"#,
    json_string!(),
    r#"|[^\s,}'"]+)"#
);
pub const USER_PASS: &str = r#"((?:^|\s)(?:-u|--user)(?:\s+|=)?)(?:"[^":]*:(?:[^"\\]|\\.)*"|'[^':]*:[^']*'|["'][^"':\r\n]*:[^\r\n]*|[^\s'"]*:(?:"(?:[^"\\]|\\.)*"|'[^']*'|[^\s'"])*)"#;
pub const SECRET_ARG: &str = r#"(--[\w-]*(?:token|secret|passw|api[_-]?key|private[_-]?key|credential)[\w-]*(?:\s+|=))(?:"(?:[^"\\]|\\.)*"|'[^']*'|["'][^\r\n]*|[^\s'"-][^\s'"]*)"#;

/// `$1` and `$2` in `to` are the match's groups.
struct Redaction {
    re: Regex,
    to: &'static str,
}

static REDACTIONS: LazyLock<Vec<Redaction>> = LazyLock::new(|| {
    let rule = |pattern: &str, flags: &str, to: &'static str| Redaction {
        re: js::re(pattern, flags),
        to,
    };

    vec![
        rule(JSON_SECRET, "gi", "$1***"),
        rule(USER_PASS, "g", "$1***"),
        rule(TOKEN_SHAPES, "g", "***"),
        rule(
            r#"(\b[a-z][a-z0-9+.-]{0,15}://)[^/\s@'"]+@"#,
            "gi",
            "$1***@",
        ),
        rule(
            r#"([?&;][\w-]*(?:token|secret|passw|key|auth|cred|sig)[\w-]*=)[^&\s'"]*"#,
            "gi",
            "$1***",
        ),
        rule(
            r#"(authorization:?\s*)(?:(?:bearer|basic|token)\s+)?[^\s'"]+"#,
            "gi",
            "$1***",
        ),
        rule(r#"\b(bearer|basic)\s+[^\s'"]+"#, "gi", "$1 ***"),
        rule(
            &format!(r#"(^|[\s'"])([A-Za-z_]\w*)=(?:{VALUE})?"#),
            "g",
            "$1$2=***",
        ),
        rule(
            &format!(r#"({SECRET_FLAG})(=|\s+)(?!-)(?:{VALUE}|["'][^\r\n]*)"#),
            "gi",
            "$1$2***",
        ),
        rule(
            &format!(r"(-H|--header|--user)(=|\s*)(?:{VALUE})"),
            "g",
            "$1$2***",
        ),
    ]
});

/// Only what is named or shaped like a secret, so `error=...` keeps its cause.
static MESSAGE_REDACTIONS: LazyLock<Vec<Redaction>> = LazyLock::new(|| {
    let rule = |pattern: &str, to: &'static str| Redaction {
        re: js::re(pattern, "gi"),
        to,
    };

    vec![
        rule(JSON_SECRET, "$1***"),
        rule(USER_PASS, "$1***"),
        rule(SECRET_ARG, "$1***"),
        rule(r#"(\b[a-z][a-z0-9+.-]{0,15}://)[^/\s@'"]+@"#, "$1***@"),
        rule(
            r#"(authorization:?\s*)(?:(?:bearer|basic|token)\s+)?[^\s'"]+"#,
            "$1***",
        ),
        rule(r#"\b(bearer|basic)\s+[^\s'"]{8,}"#, "$1 ***"),
        rule(
            &format!(
                r#"([\w-]*(?:token|secret|passw|key|auth|cred|signature)[\w-]*["']?\s*[=:]\s*)(?:{VALUE})"#
            ),
            "$1***",
        ),
        rule(TOKEN_SHAPES, "***"),
    ]
});

/// Token shapes issued by forges, chat services, cloud providers and model APIs.
const TOKEN_SHAPES: &str = concat!(
    r"\b(?:(?:gh[pousr]_|github_pat_|glpat-|sk-|xox[abprs]-)[A-Za-z0-9_-]{10,}|(?:AKIA|ASIA)[0-9A-Z]{16}|",
    key_shapes!(),
    ")"
);

/// What makes a whole document unfit to publish: narrower than the redactions, since a false match refuses it.
static SECRET_SHAPES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        TOKEN_SHAPES,
        r"-----BEGIN [A-Z ]*PRIVATE KEY",
        r#"\b[a-z][a-z0-9+.-]{0,15}://[^/\s@'":]+:[^/\s@'"*]+@"#,
        r"\b(?:bearer|basic)\s+[A-Za-z0-9._~+/=-]{16,}",
        r#"(?:token|secret|passw(?:or)?d|api[_-]?key)["']?\s*[=:]\s*["']?[^\s"'*<$]{8,}"#,
    ]
    .iter()
    .map(|pattern| js::re(pattern, "i"))
    .collect()
});

static WHITESPACE: LazyLock<Regex> = LazyLock::new(|| js::re(r"\s+", "g"));

fn expand(to: &str, msg: &Match, text: &str) -> String {
    let mut out = String::with_capacity(to.len());
    let mut chars = to.chars().peekable();

    while let Some(ch) = chars.next() {
        match (ch, chars.peek().and_then(|data| data.to_digit(10))) {
            ('$', Some(idx)) => {
                chars.next();
                out.push_str(
                    group(msg, text, usize::try_from(idx).unwrap_or(usize::MAX)).unwrap_or(""),
                );
            }
            _ => out.push(ch),
        }
    }

    out
}

/// A command line for history, whole, with secret-looking text blanked; at most 500 characters. The key of an estimate
/// is built from this text.
#[must_use]
pub fn redact_command(command: &str) -> String {
    redact(&REDACTIONS, command)
}

/// A log message with secret-looking text blanked; at most 500 characters.
#[must_use]
pub fn redact_message(message: &str) -> String {
    redact(&MESSAGE_REDACTIONS, message)
}

/// Whether `text` holds something shaped like a credential.
#[must_use]
pub fn holds_secret(text: &str) -> bool {
    SECRET_SHAPES.iter().any(|shape| shape.find(text).is_some())
}

fn redact(rules: &[Redaction], command: &str) -> String {
    let flat = replace_with(
        &WHITESPACE,
        &utf16_prefix(trim(command), 2000),
        true,
        |_| " ".to_owned(),
    );
    let blanked = rules.iter().fold(flat, |text, res| {
        replace_with(&res.re, &text, true, |msg| expand(res.to, msg, &text))
    });

    utf16_prefix(&blanked, REDACTED_MAX_CHARS)
}
