//! Small helpers every module shares: JSON field reads, JavaScript string rules, private files.

use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::Path;

use ob_shellview::js;
use regress::Regex;
use serde_json::Value;

/// A string field of a JSON object.
pub(crate) fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// Whether `re` matches anywhere in `text`.
pub(crate) fn test(re: &Regex, text: &str) -> bool {
    js::is_match(re, text)
}

/// Make `dir` and its parents with mode 0700, as `mkdirSync(dir, { recursive: true, mode: 0o700 })` does.
pub(crate) fn private_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// Make `dir` and its parents with the default mode, as `mkdirSync(dir, { recursive: true })` does.
pub(crate) fn plain_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)
}

/// `value.slice(0, n)` of a JavaScript string.
pub(crate) fn cut(text: &str, limit: usize) -> String {
    js::utf16_prefix(text, limit)
}

/// A tool name safe to draw in a terminal: `/^[\w.:-]{1,64}$/`.
pub(crate) fn is_tool_name(text: &str) -> bool {
    (1..=64).contains(&text.chars().count())
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-'))
}
