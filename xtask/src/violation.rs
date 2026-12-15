//! One finding: where, which rule and what to do.

use std::fmt;

/// A rule breach, printed as `path:line rule-id message` so editors and `rg` can follow it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Violation {
    /// File the finding is in, relative to the repo root.
    pub path: String,
    /// 1-based line.
    pub line: usize,
    /// Stable rule id, such as `bare-primitive`.
    pub rule: &'static str,
    /// What is wrong and how to fix it.
    pub message: String,
}

impl Violation {
    /// A finding at `path:line`.
    pub fn new(path: &str, line: usize, rule: &'static str, message: impl Into<String>) -> Self {
        Self {
            path: path.to_owned(),
            line,
            rule,
            message: message.into(),
        }
    }
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{} {} {}",
            self.path, self.line, self.rule, self.message
        )
    }
}
