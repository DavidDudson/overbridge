//! The regexes of the assertion gate, compiled once. They are ECMAScript patterns, run by `regress`.

use ob_glob::Paths;
use regress::Regex;

use super::GateError;

#[derive(Debug)]
pub(super) struct Patterns {
    pub(super) test_file: Paths,
    pub(super) coverage_file: Regex,
    pub(super) code_file: Regex,
    pub(super) rust_test: Paths,
    pub(super) test_call: Regex,
    pub(super) quoted_name: Regex,
    pub(super) call_open: Regex,
    pub(super) setup_only: Regex,
    pub(super) assertion: Regex,
    pub(super) threshold: Regex,
    pub(super) strong: Regex,
    pub(super) weak: Regex,
    pub(super) skip_mark: Regex,
    pub(super) any_assert: Regex,
    pub(super) snapshot: Regex,
    pub(super) inline_snapshot: Regex,
    pub(super) mock: Regex,
    pub(super) assert_rust: Regex,
}

fn compile(name: &'static str, source: &str) -> Result<Regex, GateError> {
    Regex::new(source).map_err(|source| GateError::Pattern { name, source })
}

/// A helper name as literal pattern text.
fn escape(name: &str) -> String {
    name.chars()
        .flat_map(|ch| {
            let special = ".*+?^${}()|[]\\".contains(ch);

            special.then_some('\\').into_iter().chain(Some(ch))
        })
        .collect()
}

impl Patterns {
    /// Compile every pattern; `helpers` are extra function names that count as an assertion.
    ///
    /// # Errors
    /// [`GateError::Pattern`] when a pattern does not compile (a helper name cannot cause this: it is escaped).
    pub(super) fn new(helpers: &[String]) -> Result<Self, GateError> {
        let mut assertion = vec![
            "\\bexpect(?:TypeOf)?\\s*[.(]".to_owned(),
            "\\bassert(?:[A-Z]\\w*)?\\s*[.(]".to_owned(),
            "\\bt\\.(?:is|not|true|false|truthy|falsy|deepEqual|notDeepEqual|throws|throwsAsync|notThrows|regex|snapshot|pass|fail)\\w*\\(".to_owned(),
            "\\.should\\b".to_owned(),
            "\\bfail\\s*\\(".to_owned(),
        ];
        assertion.extend(
            helpers
                .iter()
                .map(|helper| format!("\\b{}\\s*\\(", escape(helper))),
        );

        Ok(Self {
            test_file: Paths::new(&[
                "**/{test,tests,__tests__}/**",
                "**/*.{test,spec}.{,c,m}{j,t}s{,x}",
            ]),
            coverage_file: compile(
                "coverage file",
                "(^|\\/)(vitest|vite|jest)\\.(config|workspace)\\.[^/]*$|(^|\\/)(bunfig\\.toml|package\\.json|\\.nycrc[^/]*|\\.c8rc[^/]*)$",
            )?,
            code_file: compile(
                "code file",
                "\\.(?:[cm]?[jt]sx?|rs|kt|java|py|go|vue|svelte)$",
            )?,
            rust_test: Paths::new(&[
                "**/{test,tests}.rs",
                "**/*_{test,tests}.rs",
                "**/tests/**/*.rs",
            ]),
            test_call: compile(
                "test call",
                "(?<![\\w.$])(?:test|it)(?:\\.(?:only|concurrent|sequential|failing|each))*\\s*(?=\\()",
            )?,
            quoted_name: compile("quoted name", "^\\(\\s*([\"'`])")?,
            call_open: compile("call open", "^\\s*\\(")?,
            setup_only: compile(
                "setup only",
                "\\bexpect\\.(?:assertions|hasAssertions)\\s*\\(\\s*\\d*\\s*\\)",
            )?,
            assertion: compile("assertion", &assertion.join("|"))?,
            threshold: compile(
                "threshold",
                "\\b(coverageThreshold|lines?|branch(?:es)?|functions?|statements?)[\"']?\\s*[:=]\\s*(\\d+(?:\\.\\d+)?)",
            )?,
            strong: compile(
                "strong matcher",
                "\\.(?:toBe|toEqual|toStrictEqual|toMatchObject|toHaveLength|toThrow\\w*|toHaveBeenCalledWith|toMatchSnapshot|toMatchInlineSnapshot)\\(",
            )?,
            weak: compile(
                "weak matcher",
                "\\.(?:toBeTruthy|toBeFalsy|toBeDefined|toBeUndefined|toBeNull|toBeInstanceOf|toBeGreaterThan(?:OrEqual)?|toBeLessThan(?:OrEqual)?)\\(",
            )?,
            skip_mark: compile(
                "skip mark",
                "\\b(?:it|test|describe)\\.(?:skip|todo)\\b|\\bx(?:it|describe|test)\\b",
            )?,
            any_assert: compile(
                "any assertion",
                "\\bexpect(?:TypeOf)?\\s*[.(]|\\bassert(?:[A-Z]\\w*)?\\s*[.(]",
            )?,
            snapshot: compile(
                "snapshot",
                "\\.(?:toMatchSnapshot|toThrowErrorMatchingSnapshot)\\(|\\binsta::|\\bassert_(?:\\w+_)?snapshot!",
            )?,
            inline_snapshot: compile(
                "inline snapshot",
                "\\.toMatchInlineSnapshot\\(|\\bassert_(?:\\w+_)?inline_snapshot!",
            )?,
            mock: compile(
                "mock",
                "\\b(?:vi|jest)\\.(?:mock|doMock|fn|spyOn)\\b|\\.mock(?:Implementation|ReturnValue|ResolvedValue|RejectedValue)(?:Once)?\\(|#\\[automock\\]|\\bmock!\\s*\\{",
            )?,
            assert_rust: compile(
                "rust assertion",
                "\\b(?:debug_)?assert(?:_\\w+)?!|\\bmatches!",
            )?,
        })
    }

    /// Whether `path` is a JavaScript or TypeScript test file.
    #[must_use]
    pub(super) fn is_test_file(&self, path: &str) -> bool {
        self.test_file.is_match(path)
    }

    /// A source or test code file: what the test-to-source ratio counts (fixtures, docs and configs are neither).
    #[must_use]
    pub(super) fn is_code_file(&self, path: &str) -> bool {
        self.code_file.find(path).is_some()
    }

    /// A code file that holds tests.
    #[must_use]
    pub(super) fn is_test_code(&self, path: &str) -> bool {
        self.is_code_file(path) && (self.is_test_file(path) || self.rust_test.is_match(path))
    }

    /// A stored snapshot file.
    #[must_use]
    pub(super) fn is_snapshot_file(path: &str) -> bool {
        std::path::Path::new(path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("snap"))
    }

    /// A coverage configuration file.
    #[must_use]
    pub(super) fn is_coverage_file(&self, path: &str) -> bool {
        self.coverage_file.find(path).is_some()
    }

    #[must_use]
    pub(super) fn count(regex: &Regex, text: &str) -> usize {
        regex.find_iter(text).count()
    }
}

#[cfg(test)]
mod path_tests {
    use super::Patterns;

    #[test]
    fn test_paths_are_told_apart() {
        let cases = [
            ("tests/a.ts", (true, true)),
            ("a/__tests__/b.js", (true, true)),
            ("a.spec.mtsx", (true, true)),
            ("a.test.cjs", (true, true)),
            ("a.test.rs", (false, false)),
            ("a_test.rs", (false, true)),
            ("a/tests.rs", (false, true)),
            ("tests/a.md", (true, false)),
            ("contests/a.ts", (false, false)),
        ];

        for (path, want) in cases {
            assert_eq!(
                {
                    let patterns = Patterns::new(&[]).expect("patterns");

                    (patterns.is_test_file(path), patterns.is_test_code(path))
                },
                want,
                "{path}"
            );
        }
    }
}
