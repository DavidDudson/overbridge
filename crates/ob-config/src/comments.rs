//! `comments.mode`: whether agents may write comments on GitHub and Jira.

use ob_shellview::Vocabulary;
use std::path::Path;

use serde_json::Value;

use crate::risk::{COMMENTS_MODE, Overrides};
use crate::{load_root_layers, registry, resolve_config};

pub const COMMENT_REFUSAL: &str = "comments.mode is none for a repo of this workspace: agents post no comments on GitHub or Jira. Post nothing, and tell the user what the comment would have said";
pub const COMMENT_PROPOSE: &str = "comments.mode is proposal for a repo of this workspace: agents post no comments directly. Draft it with propose_reply (a review thread id, owner/repo#number or a Jira key, with body and why), then call propose_review. Only the user's approval posts it";

/// What agents may do with a comment, ordered from loosest to strictest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CommentMode {
    All,
    Proposal,
    None,
}

impl CommentMode {
    /// As `comments.mode` writes it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Proposal => "proposal",
            Self::None => "none",
        }
    }

    #[must_use]
    pub const fn refusal(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Proposal => Some(COMMENT_PROPOSE),
            Self::None => Some(COMMENT_REFUSAL),
        }
    }
}

/// What an unset `comments.mode` means.
pub(crate) const fn default_mode(next_major: bool) -> &'static str {
    if next_major { "proposal" } else { "all" }
}

/// The strictest mode of the repos; `None` when the root config cannot be read.
#[must_use]
pub fn comment_mode<Name: AsRef<str>>(
    root: &Path,
    ws: Option<&str>,
    repos: impl IntoIterator<Item = Name>,
    vocabulary: Vocabulary,
) -> CommentMode {
    let Ok(overrides) = Overrides::read(root, ws) else {
        return CommentMode::None;
    };

    match overrides.word(COMMENTS_MODE) {
        Some("all") => CommentMode::All,
        Some("proposal") => CommentMode::Proposal,
        Some(_) => CommentMode::None,
        None => mode_on(root, repos, ob_channel::next_major(), vocabulary),
    }
}

fn mode_on<Name: AsRef<str>>(
    root: &Path,
    repos: impl IntoIterator<Item = Name>,
    next_major: bool,
    vocabulary: Vocabulary,
) -> CommentMode {
    let Ok(layers) = load_root_layers(&root.join("config.yml"), vocabulary) else {
        return CommentMode::None;
    };
    let unset = match default_mode(next_major) {
        "proposal" => CommentMode::Proposal,
        _ => CommentMode::All,
    };
    let owners = registry(root);
    let of = |repo: Option<&str>| {
        // `repo` is a registered name, or the `owner/name` a command named.
        let known = owners.iter().find(|(name, slug)| {
            repo.is_some_and(|repo| name.as_str() == repo || slug.eq_ignore_ascii_case(repo))
        });
        let owner = known
            .map(|(_name, slug)| slug.as_str())
            .or_else(|| repo.filter(|repo| repo.contains('/')))
            .and_then(|slug| slug.split('/').next());
        // an unregistered slug must not borrow a same-named repo's setting
        let repo = known
            .map(|(name, _slug)| name.as_str())
            .or_else(|| repo.filter(|repo| !repo.contains('/')));

        // No repo file layer: a checked-out branch must not loosen its own rule.
        resolve_config(None, repo, layers.file(), &layers, owner).map_or(
            CommentMode::None,
            |found| match found.pointer("/comments/mode").and_then(Value::as_str) {
                Some("all") => CommentMode::All,
                Some("proposal") => CommentMode::Proposal,
                Some(_) => CommentMode::None,
                None => unset,
            },
        )
    };
    let mut each = repos.into_iter().peekable();

    if each.peek().is_none() {
        return of(None);
    }

    each.map(|repo| of(Some(repo.as_ref())))
        .max()
        .unwrap_or(CommentMode::None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_major_drafts_comments_by_default() {
        assert_eq!(
            (default_mode(false), default_mode(true)),
            ("all", "proposal")
        );
    }

    #[rstest::rstest]
    #[case::unset("", &["app"], true)]
    #[case::global("defaults:\n  comments: { mode: none }\n", &["app"], false)]
    #[case::global_without_a_repo("defaults:\n  comments: { mode: none }\n", &[], false)]
    #[case::the_repo_wins(
        "defaults:\n  comments: { mode: none }\nrepos:\n  app:\n    comments: { mode: all }\n",
        &["app"],
        true
    )]
    #[case::any_repo_refuses(
        "repos:\n  lib:\n    comments: { mode: none }\n",
        &["app", "lib"],
        false
    )]
    #[case::named_by_slug(
        "repos:\n  lib:\n    comments: { mode: none }\n",
        &["app", "o/lib"],
        false
    )]
    #[case::named_by_owner(
        "owners:\n  o:\n    comments: { mode: none }\n",
        &["o/lib"],
        false
    )]
    #[case::stranger_with_a_known_name(
        "defaults:\n  comments: { mode: none }\nrepos:\n  lib:\n    comments: { mode: all }\n",
        &["stranger/lib"],
        false
    )]
    #[case::unreadable("defaults: [", &["app"], false)]
    fn the_mode_decides_who_may_comment(
        #[case] config: &str,
        #[case] repos: &[&str],
        #[case] want: bool,
    ) {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("config.yml"),
            format!("version: 1\n{config}"),
        )
        .unwrap();

        std::fs::write(
            root.path().join("repos.toml"),
            "[repos.lib]\nurl = 'git@github.com:o/lib.git'\n",
        )
        .unwrap();

        assert_eq!(
            mode_on(
                root.path(),
                repos,
                false,
                ob_provider_all::PROVIDERS.vocabulary()
            ) == CommentMode::All,
            want
        );
    }

    #[rstest::rstest]
    #[case::stable("", false, CommentMode::All)]
    #[case::next_major("", true, CommentMode::Proposal)]
    #[case::set_beats_the_default("defaults:\n  comments: { mode: all }\n", true, CommentMode::All)]
    #[case::none_beats_proposal(
        "repos:\n  app:\n    comments: { mode: proposal }\n  lib:\n    comments: { mode: none }\n",
        false,
        CommentMode::None
    )]
    fn the_default_and_the_strictest_repo_decide(
        #[case] yaml: &str,
        #[case] next_major: bool,
        #[case] want: CommentMode,
    ) {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("config.yml"),
            format!("version: 1\n{yaml}"),
        )
        .unwrap();

        assert_eq!(
            mode_on(
                root.path(),
                ["app", "lib"],
                next_major,
                ob_provider_all::PROVIDERS.vocabulary()
            ),
            want
        );
    }
}
