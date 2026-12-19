//! `Bun.stripANSI`: the escape sequences of `ansi-regex`, removed.

use std::sync::LazyLock;

use regress::Regex;

/// None when the pattern does not compile; the goldens fail on that.
static ANSI: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"[\x1B\x9B][[\]()#;?]*(?:(?:(?:(?:;[-a-zA-Z\d\/#&.:=?%@~_]+)*|[a-zA-Z\d]+(?:;[-a-zA-Z\d\/#&.:=?%@~_]*)*)?(?:\x07|\x1B\x5C|\x9C))|(?:(?:\d{1,4}(?:;\d{0,4})*)?[\dA-PR-TZcf-nq-uy=><~]))",
    )
    .ok()
});

/// `text` without its ANSI escape sequences.
pub(super) fn strip_ansi(text: &str) -> String {
    let Some(regex) = ANSI.as_ref() else {
        return text.to_owned();
    };
    let mut out = String::with_capacity(text.len());
    let mut from = 0;

    for found in regex.find_iter(text) {
        out.push_str(text.get(from..found.start()).unwrap_or_default());
        from = found.end();
    }
    out.push_str(text.get(from..).unwrap_or_default());

    out
}
