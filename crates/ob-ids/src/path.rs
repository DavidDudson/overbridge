//! Absolute and relative path newtypes.

use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use thiserror::Error;

/// Why a path is not an `AbsPath` or `RelPath`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PathError {
    /// The path is empty.
    #[error("path is empty")]
    Empty,
    /// An `AbsPath` was given a relative path.
    #[error("'{0}' is not absolute")]
    NotAbsolute(String),
    /// A `RelPath` was given an absolute path.
    #[error("'{0}' is not relative")]
    NotRelative(String),
    /// A `RelPath` climbs out of its base with `..`.
    #[error("'{0}' climbs out of its base with '..'")]
    Escapes(String),
}

/// An absolute path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AbsPath(PathBuf);

/// A relative path that stays under its base: no leading `/`, no `..`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RelPath(PathBuf);

impl TryFrom<PathBuf> for AbsPath {
    type Error = PathError;

    fn try_from(raw: PathBuf) -> Result<Self, PathError> {
        if raw.as_os_str().is_empty() {
            Err(PathError::Empty)
        } else if raw.is_absolute() {
            Ok(Self(raw))
        } else {
            Err(PathError::NotAbsolute(raw.display().to_string()))
        }
    }
}

impl TryFrom<PathBuf> for RelPath {
    type Error = PathError;

    fn try_from(raw: PathBuf) -> Result<Self, PathError> {
        if raw.as_os_str().is_empty() {
            Err(PathError::Empty)
        } else if raw.is_absolute() {
            Err(PathError::NotRelative(raw.display().to_string()))
        } else if raw
            .components()
            .any(|component| component == Component::ParentDir)
        {
            Err(PathError::Escapes(raw.display().to_string()))
        } else {
            Ok(Self(raw))
        }
    }
}

impl FromStr for AbsPath {
    type Err = PathError;

    fn from_str(s: &str) -> Result<Self, PathError> {
        Self::try_from(PathBuf::from(s))
    }
}

impl FromStr for RelPath {
    type Err = PathError;

    fn from_str(s: &str) -> Result<Self, PathError> {
        Self::try_from(PathBuf::from(s))
    }
}

impl AsRef<Path> for AbsPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for RelPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl From<AbsPath> for PathBuf {
    fn from(value: AbsPath) -> Self {
        value.0
    }
}

impl From<RelPath> for PathBuf {
    fn from(value: RelPath) -> Self {
        value.0
    }
}

impl RelPath {
    /// This path under `base`.
    #[must_use]
    pub fn under(&self, base: &AbsPath) -> AbsPath {
        AbsPath(base.0.join(&self.0))
    }
}

#[cfg(test)]
mod tests {
    use ob_testkit::laws::{self, LawViolation};

    use super::*;

    #[test]
    fn absolute_paths() -> Result<(), LawViolation> {
        laws::fromstr_table::<AbsPath>(&[
            ("/", true),
            ("/home/a/b", true),
            ("", false),
            ("a/b", false),
            ("./a", false),
        ])?;
        laws::tryfrom_table::<AbsPath, PathBuf>(&[
            (PathBuf::from("/x"), true),
            (PathBuf::from("x"), false),
        ])
    }

    #[test]
    fn relative_paths() -> Result<(), LawViolation> {
        laws::fromstr_table::<RelPath>(&[
            ("a", true),
            ("a/b.rs", true),
            ("./a", true),
            ("", false),
            ("/a", false),
            ("..", false),
            ("a/../b", false),
        ])?;
        laws::tryfrom_table::<RelPath, PathBuf>(&[
            (PathBuf::from("src/lib.rs"), true),
            (PathBuf::from("/etc"), false),
        ])
    }

    #[test]
    fn errors_name_the_path() {
        let got: Vec<_> = ["x", "../x"]
            .iter()
            .map(|raw| {
                raw.parse::<AbsPath>()
                    .err()
                    .or_else(|| raw.parse::<RelPath>().err())
                    .map(|err| err.to_string())
            })
            .collect();
        assert_eq!(
            got,
            [
                Some("'x' is not absolute".to_owned()),
                Some("'../x' is not absolute".to_owned())
            ],
            "abs error wins when both fail"
        );
        assert_eq!(
            "../x"
                .parse::<RelPath>()
                .err()
                .map(|err| err.to_string())
                .as_deref(),
            Some("'../x' climbs out of its base with '..'"),
            "escape"
        );
    }

    #[test]
    fn under_joins_onto_a_base() -> Result<(), PathError> {
        let joined = "src/lib.rs"
            .parse::<RelPath>()?
            .under(&"/repo".parse::<AbsPath>()?);
        assert_eq!(
            PathBuf::from(joined),
            PathBuf::from("/repo/src/lib.rs"),
            "joined path"
        );
        Ok(())
    }
}
