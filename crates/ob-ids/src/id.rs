//! Identifier newtypes, one `id!` block each.

use std::num::ParseIntError;

use crate::{IdError, rules};

/// How a raw representation is read from text. String ids take it as is; numbers parse it.
pub(crate) trait FromText: Sized {
    fn from_text(kind: &'static str, text: &str) -> Result<Self, IdError>;
}

impl FromText for String {
    fn from_text(_kind: &'static str, text: &str) -> Result<Self, IdError> {
        Ok(text.to_owned())
    }
}

impl FromText for u64 {
    fn from_text(kind: &'static str, text: &str) -> Result<Self, IdError> {
        text.parse()
            .map_err(|source: ParseIntError| IdError::NotANumber { kind, source })
    }
}

/// Declares an id over `$raw`: private field, `TryFrom<$raw>` through `$rule`, `FromStr`, `Display`
/// and `From<Self> for $raw`. There is no constructor and no `Deref`.
macro_rules! id {
    ($(#[$meta:meta])* $name:ident($raw:ty), $kind:literal, $rule:path) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name($raw);

        impl TryFrom<$raw> for $name {
            type Error = IdError;
            fn try_from(raw: $raw) -> Result<Self, IdError> { $rule($kind, raw).map(Self) }
        }
        impl core::str::FromStr for $name {
            type Err = IdError;
            fn from_str(s: &str) -> Result<Self, IdError> {
                Self::try_from(<$raw as FromText>::from_text($kind, s)?)
            }
        }
        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                core::fmt::Display::fmt(&self.0, f)
            }
        }
        impl From<$name> for $raw {
            fn from(value: $name) -> Self { value.0 }
        }
    };
}

/// Borrow a string id as `&str`.
macro_rules! as_str {
    ($($name:ident),+) => {$(
        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str { &self.0 }
        }
    )+};
}

id! {
    /// An overbridge workspace name, such as `rust-strict-lint`.
    WorkspaceName(String), "workspace name", rules::name
}
id! {
    /// A registered repo name.
    RepoName(String), "repo name", rules::name
}
id! {
    /// A git branch name.
    BranchName(String), "branch name", rules::branch
}
id! {
    /// An agent session id.
    SessionId(String), "session id", rules::session
}
id! {
    /// A pull request number.
    PrNumber(u64), "PR number", rules::number
}
id! {
    /// An issue number.
    IssueNumber(u64), "issue number", rules::number
}

impl Copy for PrNumber {}
impl Copy for IssueNumber {}

as_str!(WorkspaceName, RepoName, BranchName, SessionId);

#[cfg(test)]
#[expect(
    unnameable_types,
    reason = "the id declared here exists to test the macro expansion"
)]
mod tests {
    use ob_testkit::laws::{self, LawViolation};

    use super::*;

    id! {
        /// Declared here to test the expansion on a fresh type.
        Tag(String), "tag", rules::session
    }

    #[test]
    fn expansion_has_the_documented_surface() -> Result<(), IdError> {
        let tag: Tag = "a-1".parse()?;
        assert_eq!(tag.to_string(), "a-1", "display");
        assert_eq!(String::from(tag.clone()), "a-1", "extraction");
        assert_eq!(
            Tag::try_from("a-1".to_owned()),
            Ok(tag),
            "try_from matches parse"
        );
        assert_eq!(
            "a b"
                .parse::<Tag>()
                .err()
                .map(|err| err.to_string())
                .as_deref(),
            Some("tag has invalid character ' '"),
            "error names the kind"
        );
        Ok(())
    }

    #[test]
    fn workspace_and_repo_names() -> Result<(), LawViolation> {
        let canonical = [
            "a",
            "rust-strict-lint",
            "gh-app-12",
            "ENG-123",
            "a.b_c",
            "0x",
        ];
        let table = [
            ("", false),
            ("-a", false),
            (".a", false),
            ("a b", false),
            ("a/b", false),
            ("a@b", false),
            ("é", false),
        ];
        laws::fromstr_display_roundtrip::<WorkspaceName>(&canonical)?;
        laws::fromstr_table::<WorkspaceName>(&table)?;
        laws::fromstr_display_roundtrip::<RepoName>(&canonical)?;
        laws::fromstr_table::<RepoName>(&table)?;
        laws::tryfrom_table::<WorkspaceName, String>(&[
            ("ok".to_owned(), true),
            ("o k".to_owned(), false),
            ("x".repeat(101), false),
        ])?;
        laws::tryfrom_table::<RepoName, String>(&[("ok".to_owned(), true), (String::new(), false)])
    }

    #[test]
    fn branch_names() -> Result<(), LawViolation> {
        laws::fromstr_display_roundtrip::<BranchName>(&[
            "main",
            "feat/383-x",
            "675-chore-rust",
            "a.b/c_d",
            "v1.0",
        ])?;
        laws::fromstr_table::<BranchName>(&[
            ("", false),
            ("@", false),
            ("a..b", false),
            ("a@{b", false),
            ("a//b", false),
            ("-a", false),
            ("/a", false),
            ("a/", false),
            ("a.", false),
            ("a b", false),
            ("a~b", false),
            ("a^b", false),
            ("a:b", false),
            ("a?b", false),
            ("a*b", false),
            ("a[b", false),
            ("a\\b", false),
            (".a", false),
            ("a/.b", false),
            ("a.lock", false),
            ("a.lock/b", false),
        ])?;
        laws::tryfrom_table::<BranchName, String>(&[
            ("ok".to_owned(), true),
            ("x".repeat(256), false),
        ])
    }

    #[test]
    fn session_ids() -> Result<(), LawViolation> {
        laws::fromstr_display_roundtrip::<SessionId>(&[
            "abc",
            "ce00471c-ecfc-4714-954a-23ce45638140",
            "A_b-9",
        ])?;
        laws::fromstr_table::<SessionId>(&[
            ("", false),
            ("a b", false),
            ("a.b", false),
            ("a/b", false),
        ])?;
        laws::tryfrom_table::<SessionId, String>(&[
            ("ok".to_owned(), true),
            ("x".repeat(129), false),
        ])
    }

    #[test]
    fn numbers() -> Result<(), LawViolation> {
        laws::fromstr_display_roundtrip::<PrNumber>(&["1", "675", "18446744073709551615"])?;
        laws::fromstr_table::<PrNumber>(&[
            ("0", false),
            ("", false),
            ("-1", false),
            ("#5", false),
            ("1.5", false),
            ("18446744073709551616", false),
        ])?;
        laws::tryfrom_table::<PrNumber, u64>(&[(1, true), (0, false)])?;
        laws::fromstr_display_roundtrip::<IssueNumber>(&["1", "677"])?;
        laws::fromstr_table::<IssueNumber>(&[("0", false), ("x", false)])?;
        laws::tryfrom_table::<IssueNumber, u64>(&[(9, true), (0, false)])
    }

    #[test]
    fn errors_are_specific() {
        let cases = [
            (
                "workspace name",
                "".parse::<WorkspaceName>().err().map(|err| err.to_string()),
            ),
            (
                "workspace name",
                "-a".parse::<WorkspaceName>()
                    .err()
                    .map(|err| err.to_string()),
            ),
            (
                "pr",
                "0".parse::<PrNumber>().err().map(|err| err.to_string()),
            ),
            (
                "pr",
                "x".parse::<PrNumber>().err().map(|err| err.to_string()),
            ),
        ];
        let want = [
            "workspace name is empty",
            "workspace name '-a' is not allowed: must start with a letter or digit",
            "PR number must be above zero",
            "PR number is not a number: invalid digit found in string",
        ];
        for ((label, got), want) in cases.iter().zip(want) {
            assert_eq!(got.as_deref(), Some(want), "{label}");
        }
    }
}
