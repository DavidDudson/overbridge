use std::str::FromStr;

use crate::IdError;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RepoSlug(String);

pub(crate) fn is_part(text: &str) -> bool {
    !matches!(text, "" | "." | "..")
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

impl FromStr for RepoSlug {
    type Err = IdError;

    fn from_str(text: &str) -> Result<Self, IdError> {
        text.split_once('/')
            .filter(|(owner, name)| is_part(owner) && is_part(name))
            .map(|_| Self(text.to_owned()))
            .ok_or_else(|| IdError::Rejected {
                kind: "repo slug",
                value: text.to_owned(),
                why: "expected owner/name",
            })
    }
}

impl AsRef<str> for RepoSlug {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl core::fmt::Display for RepoSlug {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Display::fmt(&self.0, f)
    }
}

#[cfg(test)]
mod tests {
    use ob_testkit::laws::{self, LawViolation};

    use super::*;

    #[test]
    fn a_slug_is_an_owner_and_a_name() -> Result<(), LawViolation> {
        laws::fromstr_display_roundtrip::<RepoSlug>(&[
            "o/r",
            "Acme/my.repo_2-x",
            "o/.github",
            "o/...",
        ])?;
        laws::fromstr_table::<RepoSlug>(&[
            ("o/r", true),
            ("", false),
            ("o", false),
            ("/r", false),
            ("o/", false),
            ("o/r/x", false),
            ("o /r", false),
            ("./r", false),
            ("../r", false),
            ("o/.", false),
            ("o/..", false),
        ])
    }
}
