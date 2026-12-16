//! Every regular expression of the crate, compiled once. A [`Patterns`] value is proof that all of them compile, so
//! the code that matches takes `&Patterns` and has no failure path of its own; only the entry points that load the set return an error.

use std::sync::LazyLock;

use regex::Regex;

use crate::error::DiffError;

/// The compiled patterns of the crate.
#[derive(Debug)]
pub(crate) struct Patterns {
    pub(crate) never: Regex,
    pub(crate) slash_comment: Regex,
    pub(crate) hash_comment: Regex,
    pub(crate) double_slash: Regex,
    pub(crate) js_imports: Regex,
    pub(crate) js_opener: Regex,
    pub(crate) py_imports: Regex,
    pub(crate) py_opener: Regex,
    pub(crate) rust_imports: Regex,
    pub(crate) rust_opener: Regex,
    pub(crate) go_imports: Regex,
    pub(crate) go_opener: Regex,
    pub(crate) jvm_imports: Regex,
    pub(crate) c_imports: Regex,
    pub(crate) generated_min: Regex,
    pub(crate) generated_ext: Regex,
    pub(crate) generated_dir: Regex,
    pub(crate) generated_header: Regex,
    pub(crate) test_dir: Regex,
    pub(crate) test_suffix: Regex,
    pub(crate) test_dash: Regex,
    pub(crate) test_py: Regex,
    pub(crate) test_jvm: Regex,
    pub(crate) token: Regex,
    pub(crate) comment_opener: Regex,
    pub(crate) jump: Regex,
    pub(crate) continues: Regex,
    pub(crate) member: Regex,
    pub(crate) star_line: Regex,
    pub(crate) directive: Regex,
    pub(crate) block_comment: Regex,
    pub(crate) hunk_header: Regex,
    pub(crate) unsafe_char: Regex,
    pub(crate) js_number: Regex,
    pub(crate) import_quoted: Regex,
    pub(crate) import_word: Regex,
    pub(crate) closers_only: Regex,
}

static PATTERNS: LazyLock<Result<Patterns, DiffError>> = LazyLock::new(Patterns::compile);

/// The compiled set, or the first pattern that failed to compile.
pub(crate) fn patterns() -> Result<&'static Patterns, DiffError> {
    PATTERNS.as_ref().map_err(Clone::clone)
}

fn compile(name: &'static str, pattern: &str) -> Result<Regex, DiffError> {
    Regex::new(pattern).map_err(|source| DiffError::Pattern { name, source })
}

impl Patterns {
    fn compile() -> Result<Self, DiffError> {
        Ok(Self {
            never: compile("never", r"a\A")?,
            slash_comment: compile("slash_comment", r"^(//|/\*|\*/)")?,
            hash_comment: compile("hash_comment", r"^#")?,
            double_slash: compile("double_slash", r"^//")?,
            js_imports: compile(
                "js_imports",
                r#"(?m)^\s*(?:import\s+(?:type\s+)?(?:[^;'"]*?\sfrom\s*)?['"][^'"]+['"]|export\s+(?:type\s+)?(?:\*|\{[^}]*\})(?:\s+as\s+[A-Za-z0-9_]+)?\s+from\s*['"][^'"]+['"]|(?:const|let|var)\s+[^=;]+=\s*require\(\s*['"][^'"]+['"]\s*\))\s*;?\s*$"#,
            )?,
            js_opener: compile(
                "js_opener",
                r"^(?:import|export)\s+(?:type\s+)?(?:[A-Za-z0-9_$]+\s*,\s*)?\{$",
            )?,
            py_imports: compile(
                "py_imports",
                r"(?m)^\s*(?:from\s+[A-Za-z0-9_.]+\s+import\s+(?:\([^)]*\)|[^\n(]+)|import\s+[^\n]+)\s*$",
            )?,
            py_opener: compile("py_opener", r"^from\s+\S+\s+import\s*\($")?,
            rust_imports: compile(
                "rust_imports",
                r"(?m)^\s*(?:pub(?:\([^)]*\))?\s+)?(?:use\s+[^;]+;|extern\s+crate\s+[^;]+;)\s*$",
            )?,
            rust_opener: compile(
                "rust_opener",
                r"^(?:pub(?:\([^)]*\))?\s+)?use\s+[A-Za-z0-9_:]*\{$",
            )?,
            go_imports: compile(
                "go_imports",
                r#"(?m)^\s*import\s*(?:\([^)]*\)|(?:[A-Za-z0-9_.]+\s+)?"[^"]+")\s*$"#,
            )?,
            go_opener: compile("go_opener", r"^import\s*\($")?,
            jvm_imports: compile(
                "jvm_imports",
                r"(?m)^\s*(?:import|using|package)\s+[^\n;]+;?\s*$",
            )?,
            c_imports: compile(
                "c_imports",
                r#"(?m)^\s*#\s*(?:include|import)\s+[<"][^>"]+[>"]\s*$"#,
            )?,
            generated_min: compile("generated_min", r"\.min\.(js|css)$")?,
            generated_ext: compile("generated_ext", r"\.(pb\.go|generated\.[A-Za-z0-9_]+)$")?,
            generated_dir: compile("generated_dir", r"(^|/)(dist|__generated__)/")?,
            generated_header: compile(
                "generated_header",
                r"(?i)@generated|\bDO NOT EDIT\b|\bauto-?generated\b|\bgenerated (?:by|file|code)\b",
            )?,
            test_dir: compile("test_dir", r"(^|/)(__tests__|tests?|specs?|e2e)/")?,
            test_suffix: compile("test_suffix", r"\.(test|spec|stories)\.[A-Za-z0-9_]+$")?,
            test_dash: compile("test_dash", r"[_-]tests?\.[A-Za-z0-9_]+$")?,
            test_py: compile("test_py", r"(^|/)test_[^/]+\.py$")?,
            test_jvm: compile("test_jvm", r"Tests?\.(kt|java|cs|swift)$")?,
            token: compile(
                "token",
                r#""(?:[^"\\]|\\[^\n\r\u{2028}\u{2029}])*"|'(?:[^'\\]|\\[^\n\r\u{2028}\u{2029}])*'|`(?:[^`\\]|\\[^\n\r\u{2028}\u{2029}])*`|[A-Za-z_$][A-Za-z0-9_$]*|[0-9][A-Za-z0-9_.]*|[-+*/%=!<>&|^~?.:]{2,3}|\S"#,
            )?,
            comment_opener: compile("comment_opener", r"//|/\*|#|--")?,
            jump: compile("jump", r"(?-u:\b)(?:return|throw|break|continue|yield)\s*$")?,
            continues: compile(
                "continues",
                r"^\s*(?:[(\[`+\-/*.]|(?:if|while|for|else|do)(?-u:\b))",
            )?,
            member: compile(
                "member",
                r#"^(?:[A-Za-z0-9_$]+(?:\s+as\s+[A-Za-z0-9_$]+)?|type\s+[A-Za-z0-9_$]+|"[^"]+"|[A-Za-z0-9_.]+\s+"[^"]+"),?$"#,
            )?,
            star_line: compile("star_line", r"^\*(\s|$)")?,
            directive: compile(
                "directive",
                r"^(?:#!|//\s*(?:go:|#|@ts-|eslint|prettier|nolint|nosec|biome|istanbul)|/\*\s*(?:eslint|prettier|istanbul|webpack)|#\s*(?:type:|noqa|pragma|nosec|shellcheck|pylint|pyright|mypy|fmt:|isort:))",
            )?,
            block_comment: compile("block_comment", r"/\*[^\n\r\u{2028}\u{2029}]*?\*/")?,
            hunk_header: compile(
                "hunk_header",
                r"^@@ -([0-9]+)(?:,([0-9]+))? \+([0-9]+)(?:,([0-9]+))? @@",
            )?,
            unsafe_char: compile("unsafe_char", r"[\p{Cc}\p{Cf}--[\t\r]]")?,
            js_number: compile(
                "js_number",
                r"^(?:[+-]?(?:[0-9]+\.?[0-9]*(?:[eE][+-]?[0-9]+)?|\.[0-9]+(?:[eE][+-]?[0-9]+)?|Infinity)|0[xX][0-9a-fA-F]+|0[oO][0-7]+|0[bB][01]+)$",
            )?,
            import_quoted: compile("import_quoted", r#"['"<]([^'">]+)['">]"#)?,
            import_word: compile(
                "import_word",
                r"(?-u:\b)(?:from|import|use|using|include)\s+([A-Za-z0-9_.:]+)",
            )?,
            closers_only: compile("closers_only", r"^[)\]}>,;\s]+$")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::patterns;

    #[test]
    fn every_pattern_compiles() {
        assert!(patterns().is_ok(), "a built-in pattern is invalid");
    }
}
