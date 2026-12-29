use std::collections::BTreeSet;
use std::str::FromStr;

use thiserror::Error;

use crate::slug::is_part;
use crate::{IssueNumber, PrNumber};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("not a github.com URL")]
pub struct GithubUrlError;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GithubOwner(String);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GithubName(String);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GithubRepo {
    owner: GithubOwner,
    name: GithubName,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GithubTarget {
    Pull(PrNumber),
    Issue(IssueNumber),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubUrl {
    repo: GithubRepo,
    target: GithubTarget,
    ends_at_number: bool,
}

impl AsRef<str> for GithubOwner {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for GithubName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl core::fmt::Display for GithubRepo {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}/{}", self.owner.0, self.name.0)
    }
}

impl core::fmt::Display for GithubUrl {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let repo = &self.repo;
        match self.target {
            GithubTarget::Pull(number) => write!(f, "https://github.com/{repo}/pull/{number}"),
            GithubTarget::Issue(number) => write!(f, "https://github.com/{repo}/issues/{number}"),
        }
    }
}

impl GithubRepo {
    #[must_use]
    pub const fn owner(&self) -> &GithubOwner {
        &self.owner
    }

    #[must_use]
    pub const fn name(&self) -> &GithubName {
        &self.name
    }
}

impl GithubUrl {
    #[must_use]
    pub const fn repo(&self) -> &GithubRepo {
        &self.repo
    }

    #[must_use]
    pub const fn target(&self) -> GithubTarget {
        self.target
    }

    #[must_use]
    pub const fn ends_at_number(&self) -> bool {
        self.ends_at_number
    }
}

fn part(text: &str) -> Option<String> {
    is_part(text).then(|| text.to_owned())
}

fn repo(owner: &str, name: &str) -> Option<GithubRepo> {
    Some(GithubRepo {
        owner: GithubOwner(part(owner)?),
        name: GithubName(part(name)?),
    })
}

fn is_github(authority: &str) -> bool {
    let host = match authority.split_once('@') {
        Some((user, host)) if !user.contains(['/', '?', '#', '\\']) => host,
        Some(_) => return false,
        None => authority,
    };
    host == "github.com"
}

fn path_after_authority(url: &str) -> Option<&str> {
    let (authority, path) = url.split_once('/')?;
    is_github(authority).then_some(path)
}

fn https_path(url: &str) -> Option<&str> {
    path_after_authority(url.strip_prefix("https://")?)
}

fn scp_path(url: &str) -> Option<&str> {
    let (authority, path) = url.split_once(':')?;
    is_github(authority).then_some(path)
}

fn remote_path(url: &str) -> Option<&str> {
    ["https://", "http://", "ssh://", "git://"]
        .iter()
        .find_map(|scheme| url.strip_prefix(scheme))
        .map_or_else(|| scp_path(url), path_after_authority)
}

fn remote(url: &str) -> Option<GithubRepo> {
    let path = remote_path(url)?;
    let path = path.strip_suffix('/').unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    let name = name
        .strip_suffix(".git")
        .filter(|stem| !stem.is_empty())
        .unwrap_or(name);
    repo(owner, name)
}

fn page(url: &str) -> Option<GithubUrl> {
    let mut parts = https_path(url)?.splitn(4, '/');
    let (owner, name, kind, rest) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (digits, tail) = rest.split_at_checked(end)?;
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let target = match kind {
        "pull" => GithubTarget::Pull(digits.parse().ok()?),
        "issues" => GithubTarget::Issue(digits.parse().ok()?),
        _ => return None,
    };
    Some(GithubUrl {
        repo: repo(owner, name)?,
        target,
        ends_at_number: matches!(tail, "" | "/"),
    })
}

impl FromStr for GithubRepo {
    type Err = GithubUrlError;

    fn from_str(url: &str) -> Result<Self, GithubUrlError> {
        remote(url).ok_or(GithubUrlError)
    }
}

impl FromStr for GithubUrl {
    type Err = GithubUrlError;

    fn from_str(url: &str) -> Result<Self, GithubUrlError> {
        page(url).ok_or(GithubUrlError)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WatchKeys(BTreeSet<String>);

impl<'a> FromIterator<&'a str> for WatchKeys {
    fn from_iter<I: IntoIterator<Item = &'a str>>(urls: I) -> Self {
        Self(
            urls.into_iter()
                .filter_map(|unit| {
                    let url = unit.parse::<GithubUrl>().ok()?;
                    let GithubTarget::Pull(number) = url.target() else {
                        return None;
                    };
                    Some(format!(
                        "{}#{number}",
                        url.repo().to_string().to_lowercase()
                    ))
                })
                .collect(),
        )
    }
}

impl From<WatchKeys> for BTreeSet<String> {
    fn from(keys: WatchKeys) -> Self {
        keys.0
    }
}

#[cfg(test)]
mod tests {
    use ob_testkit::laws::{self, LawViolation};

    use super::*;

    #[test]
    fn a_github_remote_has_an_owner_and_name_slug() {
        let cases = [
            ("git@github.com:Acme/App.git", Some("Acme/App")),
            ("https://github.com/acme/app/", Some("acme/app")),
            ("https://github.com@github.com/o/r.git", Some("o/r")),
            ("https://github.com/o/r.git/", Some("o/r")),
            ("https://github.com/acme/app.git.git", Some("acme/app.git")),
            ("https://github.com/o/.git", Some("o/.git")),
            ("git@github.com:acme/app.git extra", None),
            ("https://github.com/acme", None),
            ("https://github.com/acme/app/tree/main", None),
            ("https://gitlab.com/acme/app", None),
            ("https://notgithub.com/o/r", None),
        ];

        for (url, want) in cases {
            let slug = url.parse::<GithubRepo>().ok().map(|repo| repo.to_string());

            assert_eq!(slug.as_deref(), want, "{url}");
        }
    }

    #[test]
    fn remote_urls_name_a_github_repo() -> Result<(), LawViolation> {
        laws::fromstr_table::<GithubRepo>(&[
            ("https://github.com/o/r", true),
            ("https://github.com/o/r/", true),
            ("https://github.com/o/r.git", true),
            ("https://github.com/o/r.git/", true),
            ("https://user@github.com/o/r", true),
            ("https://x-access-token:t@github.com/o/r.git", true),
            ("ssh://git@github.com/o/r", true),
            ("ssh://git@github.com/o/r.git", true),
            ("git@github.com:o/r", true),
            ("git@github.com:o/r.git", true),
            ("git@github.com:Acme/my.repo_2-x.git", true),
            ("https://github.com/o/.git", true),
            ("", false),
            ("o/r", false),
            ("https://notgithub.com/o/r", false),
            ("git@notgithub.com:o/r", false),
            ("https://evil.com/github.com/o/r", false),
            ("https://github.com.evil.com/o/r", false),
            ("https://github.com@evil.com/o/r", false),
            ("https://a@b@github.com/o/r", false),
            ("https://evil.com\\@github.com/o/r", false),
            ("https://evil.com?@github.com/o/r", false),
            ("http://github.com/o/r", true),
            ("git://github.com/o/r", true),
            ("ssh://github.com/o/r", true),
            ("org-123@github.com:o/r.git", true),
            ("x/git@github.com:o/r", false),
            ("git://notgithub.com/o/r", false),
            ("ftp://github.com/o/r", false),
            ("github.com/o/r", false),
            ("github.com:o/r", true),
            ("ssh://git@github.com:22/o/r", false),
            ("ssh://git@ssh.github.com:443/o/r", false),
            ("see https://github.com/o/r", false),
            ("https://github.com/o", false),
            ("https://github.com/o/", false),
            ("https://github.com//r", false),
            ("https://github.com/o/..", false),
            ("https://github.com/../r", false),
            ("https://github.com/o/...git", false),
            ("https://github.com/o/r/extra", false),
            ("https://github.com/o/r//", false),
            ("https://github.com/o/r?tab=readme", false),
            ("git@github.com:o/r.git extra", false),
            ("https://gitlab.com/o/r", false),
        ])
    }

    #[test]
    fn a_repo_prints_as_owner_and_name() {
        let cases = [
            ("git@github.com:Acme/Widget.git", "Acme/Widget"),
            ("https://github.com/o/app.git.git", "o/app.git"),
            ("https://github.com/o/.git", "o/.git"),
        ];
        for (url, want) in cases {
            let repo = url.parse::<GithubRepo>().ok();
            assert_eq!(
                repo.map(|repo| repo.to_string()).as_deref(),
                Some(want),
                "{url}"
            );
        }
    }

    #[test]
    fn pull_and_issue_urls_name_their_target() {
        let cases = [
            (
                "https://github.com/o/r/pull/7",
                Some(("o/r", "pull/7", true)),
            ),
            (
                "https://github.com/o/r/pull/7/",
                Some(("o/r", "pull/7", true)),
            ),
            (
                "https://u@github.com/o/r/pull/7",
                Some(("o/r", "pull/7", true)),
            ),
            (
                "https://github.com/o/r/issues/12",
                Some(("o/r", "issues/12", true)),
            ),
            (
                "https://github.com/o/r/pull/7/files",
                Some(("o/r", "pull/7", false)),
            ),
            (
                "https://github.com/o/r/pull/7?w=1",
                Some(("o/r", "pull/7", false)),
            ),
            (
                "https://github.com/o/r/pull/7#d",
                Some(("o/r", "pull/7", false)),
            ),
            ("https://notgithub.com/o/r/pull/7", None),
            ("https://evil.com/github.com/o/r/pull/7", None),
            ("git@github.com:o/r/pull/7", None),
            ("https://github.com/o/r/pull/0", None),
            ("https://github.com/o/r/pull/x", None),
            ("https://github.com/o/r/pull/7x", None),
            ("https://github.com/o/r/pull/", None),
            ("https://github.com/o/r/commit/7", None),
            ("https://github.com/o/pull/7", None),
        ];
        for (url, want) in cases {
            let got = url.parse::<GithubUrl>().ok().map(|found| {
                let target = match found.target() {
                    GithubTarget::Pull(number) => format!("pull/{number}"),
                    GithubTarget::Issue(number) => format!("issues/{number}"),
                };
                (found.repo().to_string(), target, found.ends_at_number())
            });
            let want = want.map(|(repo, target, bare): (&str, &str, bool)| {
                (repo.to_owned(), target.to_owned(), bare)
            });
            assert_eq!(got, want, "{url}");
        }
    }

    #[test]
    fn a_url_prints_in_canonical_form() {
        let url = "https://u@github.com/o/r/pull/7/files"
            .parse::<GithubUrl>()
            .ok();
        assert_eq!(
            url.map(|url| url.to_string()).as_deref(),
            Some("https://github.com/o/r/pull/7")
        );
    }
}
