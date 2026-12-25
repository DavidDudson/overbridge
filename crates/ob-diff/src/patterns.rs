//! Every regex of the crate, compiled once.
//!
//! A [`Patterns`] value proves they all compile, so matching code takes `&Patterns` and has no failure path; only the
//! entry points that load the set return an error.

use std::sync::LazyLock;

use ob_glob::Paths;
use regex::Regex;

use crate::error::DiffError;

#[derive(Debug)]
pub(crate) struct Patterns {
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
    pub(crate) lockfiles: Paths,
    pub(crate) generated: Paths,
    pub(crate) generated_stem: Paths,
    pub(crate) generated_header: Regex,
    pub(crate) test_path: Paths,
    pub(crate) test_stem: Paths,
    pub(crate) token: Regex,
    pub(crate) jump: Regex,
    pub(crate) continues: Regex,
    pub(crate) member: Regex,
    pub(crate) directive: Regex,
    pub(crate) block_comment: Regex,
    pub(crate) hunk_header: Regex,
    pub(crate) unsafe_char: Regex,
    pub(crate) js_number: Regex,
    pub(crate) import_quoted: Regex,
    pub(crate) import_word: Regex,
}

static PATTERNS: LazyLock<Result<Patterns, DiffError>> = LazyLock::new(Patterns::compile);

pub(crate) fn patterns() -> Result<&'static Patterns, DiffError> {
    PATTERNS.as_ref().map_err(Clone::clone)
}

fn compile(name: &'static str, pattern: &str) -> Result<Regex, DiffError> {
    Regex::new(pattern).map_err(|source| DiffError::Pattern { name, source })
}

impl Patterns {
    fn compile() -> Result<Self, DiffError> {
        Ok(Self {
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
                r"(?m)^\s*(?:from\s+[A-Za-z0-9_.]+\s+import\s+(?:\([^)]*\)|[^\n(;#]+)|import\s+[^\n;#]+)\s*;?\s*(?:#[^\n]*)?$",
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
                r"(?m)^\s*(?:(?:import|package)[ \t]+[^\n;(=]+;?|(?:global[ \t]+)?using[ \t]+(?:(?:static[ \t]+)?[A-Za-z_][A-Za-z0-9_.:]*|[A-Za-z_][A-Za-z0-9_]*[ \t]*=[ \t]*[A-Za-z0-9_.:<>,?\[\] \t]+);)\s*$",
            )?,
            c_imports: compile(
                "c_imports",
                r#"(?m)^\s*#\s*(?:include|import)\s+[<"][^>"]+[>"]\s*$"#,
            )?,
            lockfiles: Paths::any_case(&[
                "**/?*.lock",
                "**/{package-lock.json,npm-shrinkwrap.json,pnpm-lock.yaml,bun.lockb,go.sum}",
                "**/{gradle.lockfile,packages.lock.json,package.resolved,cabal.project.freeze}",
                "**/.terraform.lock.hcl",
            ]),
            generated: Paths::new(&["**/{dist,__generated__}/**", "**/*.{min.js,min.css,pb.go}"]),
            generated_stem: Paths::new(&["**/*.generated"]),
            generated_header: compile(
                "generated_header",
                r"(?i)^\s*(?://|/\*|\*|#|--|<!--|;)[\s/*#!<-]*(?:.*(?:@generated\b|(?-i:\bDO NOT EDIT\b))|(?:(?:this (?:file|code) (?:is|was|has been) )?(?:automatically |auto-?)?generated (?:by|file|code|from)|auto-?generated|code generated)\b|.*\b(?:file|code) (?:is|was|has been) (?:automatically |auto-?)?generated\b)",
            )?,
            test_path: Paths::new(&[
                "**/{__tests__,test,tests,e2e}/**",
                "**/spec/**/*.rb",
                "**/*_spec.rb",
                "**/test_?*.py",
                "**/*{Test,Tests}.{kt,java,cs,swift}",
            ]),
            test_stem: Paths::new(&["**/*.{test,spec,stories}", "**/*[_-]{test,tests}"]),
            token: compile(
                "token",
                r#""(?:[^"\\]|\\[^\n\r\u{2028}\u{2029}])*"|'(?:[^'\\]|\\[^\n\r\u{2028}\u{2029}])*'|`(?:[^`\\]|\\[^\n\r\u{2028}\u{2029}])*`|[A-Za-z_$][A-Za-z0-9_$]*|[0-9][A-Za-z0-9_.]*|[-+*/%=!<>&|^~?.:]{2,3}|\S"#,
            )?,
            jump: compile("jump", r"(?-u:\b)(?:return|throw|break|continue|yield)\s*$")?,
            continues: compile(
                "continues",
                r"^\s*(?:[(\[`+\-/*.]|(?:if|while|for|else|do)(?-u:\b))",
            )?,
            member: compile(
                "member",
                r#"^(?:[A-Za-z0-9_$]+(?:\s+as\s+[A-Za-z0-9_$]+)?|type\s+[A-Za-z0-9_$]+|"[^"]+"|[A-Za-z0-9_.]+\s+"[^"]+"),?$"#,
            )?,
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
