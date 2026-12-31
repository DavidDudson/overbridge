//! `comments.mode`: whether agents may write comments on GitHub and Jira.

use std::path::Path;

use serde_json::Value;

use crate::{load_root_layers, registry, resolve_config};

pub const COMMENT_REFUSAL: &str = "comments.mode is none for a repo of this workspace: agents post no comments on GitHub or Jira. Post nothing, and tell the user what the comment would have said";

/// `false` when any of the repos says `none`, or the root config cannot be read.
#[must_use]
pub fn agents_may_comment<Name: AsRef<str>>(
    root: &Path,
    repos: impl IntoIterator<Item = Name>,
) -> bool {
    let Ok(layers) = load_root_layers(&root.join("config.yml")) else {
        return false;
    };
    let owners = registry(root);
    let allows = |repo: Option<&str>| {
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
        resolve_config(None, repo, layers.file(), &layers, owner).is_ok_and(|found| {
            found.pointer("/comments/mode").and_then(Value::as_str) != Some("none")
        })
    };
    let mut each = repos.into_iter().peekable();

    if each.peek().is_none() {
        return allows(None);
    }

    each.all(|repo| allows(Some(repo.as_ref())))
}

#[cfg(test)]
mod tests {
    use super::*;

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

        assert_eq!(agents_may_comment(root.path(), repos), want);
    }
}
