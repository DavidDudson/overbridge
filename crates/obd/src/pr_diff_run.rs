use std::path::{Path, PathBuf};

use ob_action::{DiffView, RepoDiff};
use ob_config_run::diff_settings::{Settings, settings_for};
use ob_gh::{DiffCache, GhClient, GhError, open_pr_diff, pr_diff};

use crate::diff_notes::notes_of;
use crate::diff_run::env_of;
use crate::handler::Reply;
use crate::ticket_run::Tickets;
use crate::watch_stacks::repo_slugs;

pub(crate) const PATH: &str = "/view/pr-diff";

#[derive(Debug, Clone)]
pub(crate) struct PrDiffHandle {
    gh: GhClient,
    cache: DiffCache,
    root: PathBuf,
    tickets: Tickets,
}

impl PrDiffHandle {
    pub(crate) fn new(gh: GhClient, root: PathBuf) -> Self {
        Self {
            gh,
            cache: DiffCache::default(),
            root,
            tickets: Tickets::default(),
        }
    }

    pub(crate) const fn gh(&self) -> &GhClient {
        &self.gh
    }

    pub(crate) const fn tickets(&self) -> &Tickets {
        &self.tickets
    }

    pub(crate) const fn cache(&self) -> &DiffCache {
        &self.cache
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }
}

pub(crate) fn named(query: Option<&str>) -> Option<(&str, u64, Option<&str>)> {
    let pair = |name: &str| {
        query?
            .split('&')
            .filter_map(|part| part.split_once('='))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
    };
    Some((pair("repo")?, pair("number")?.parse().ok()?, pair("since")))
}

/// The diff settings of the registered repo whose GitHub slug is `slug`, read from the root config
/// each time, as a PR under review has no worktree.
pub(crate) fn settings_of(root: &Path, slug: &str) -> Settings {
    let name = repo_slugs(root)
        .unwrap_or_default()
        .into_iter()
        .find(|(_, held)| {
            held.as_deref()
                .is_some_and(|held| held.eq_ignore_ascii_case(slug))
        })
        .map_or_else(|| slug.to_owned(), |(name, _)| name);
    let layers = ob_config::load_root_layers(
        &root.join("config.yml"),
        crate::providers::PROVIDERS.vocabulary(),
    )
    .ok();

    // `diff` is root-only, so the meta folder, which holds no repo file, stands for the checkout.
    let dir = crate::files::meta_dir(root);

    settings_for(&env_of(root), layers.as_ref(), &dir, &name)
}

fn view_of(repo: &str, read: Result<Option<String>, GhError>, settings: &Settings) -> DiffView {
    let (diff, error) = match read {
        Ok(None) => return DiffView::default(),
        Ok(Some(diff)) => (diff, None),
        Err(error) => (String::new(), Some(error.to_string())),
    };
    let notes = notes_of(&diff, settings);
    DiffView {
        repos: vec![RepoDiff {
            repo: repo.to_owned(),
            diff,
            base: None,
            notes,
            index: None,
            error,
        }],
        ..DiffView::default()
    }
}

fn view_in(root: &Path, repo: &str, read: Result<Option<String>, GhError>) -> DiffView {
    view_of(repo, read, &settings_of(root, repo))
}

fn flagged(query: Option<&str>, name: &str) -> bool {
    query.is_some_and(|query| {
        query
            .split('&')
            .any(|part| part.split_once('=') == Some((name, "1")))
    })
}

fn raw_reply(read: Result<String, GhError>) -> Reply {
    Reply::json(
        200,
        &match read {
            Ok(diff) => serde_json::json!({ "diff": diff }),
            Err(error) => serde_json::json!({ "error": error.to_string() }),
        },
    )
}

pub(crate) async fn answer(handle: &PrDiffHandle, query: Option<&str>) -> Reply {
    let Some((repo, number, since)) = named(query) else {
        return Reply::json(
            400,
            &serde_json::json!({ "error": "repo and number are needed" }),
        );
    };
    if flagged(query, "raw") {
        let fresh = flagged(query, "fresh");
        return raw_reply(pr_diff(&handle.gh, &handle.cache, repo, number, fresh).await);
    }
    let read = open_pr_diff(&handle.gh, &handle.cache, repo, number, since).await;
    let (repo, root) = (repo.to_owned(), handle.root.clone());
    tokio::task::spawn_blocking(move || {
        Reply::json(
            200,
            &serde_json::to_value(view_in(&root, &repo, read)).unwrap_or_default(),
        )
    })
    .await
    .unwrap_or_else(|error| Reply::json(500, &serde_json::json!({ "error": error.to_string() })))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::read(Ok("d\n".to_owned()), r#"{"diff":"d\n"}"#)]
    #[case::failed(Err(GhError::Transport("down".into())), r#"{"error":"GitHub request failed: down"}"#)]
    fn a_raw_read_answers_the_diff_or_why_not(
        #[case] read: Result<String, GhError>,
        #[case] want: &str,
    ) {
        assert_eq!(raw_reply(read).body, want);
    }

    #[rstest]
    #[case::set("number=7&raw=1", true)]
    #[case::off("number=7&raw=0", false)]
    #[case::absent("number=7", false)]
    fn a_flag_is_set_only_by_one(#[case] query: &str, #[case] want: bool) {
        assert_eq!(flagged(Some(query), "raw"), want);
    }

    #[rstest]
    #[case::both(Some("repo=acme/app&number=7"), Some(("acme/app", 7, None)))]
    #[case::since(Some("repo=acme/app&number=7&since=ab12"), Some(("acme/app", 7, Some("ab12"))))]
    #[case::no_number(Some("repo=acme/app"), None)]
    #[case::not_a_number(Some("repo=acme/app&number=x"), None)]
    #[case::nothing(None, None)]
    fn the_query_names_the_pr(
        #[case] query: Option<&str>,
        #[case] want: Option<(&str, u64, Option<&str>)>,
    ) {
        assert_eq!(named(query), want);
    }

    #[test]
    fn the_repos_diff_settings_shape_the_notes() {
        let root = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| std::fs::write(root.path().join(name), text).unwrap();
        write(
            "repos.toml",
            "[repos.app]\nurl = \"git@github.com:Acme/App.git\"\n",
        );
        write(
            "config.yml",
            "repos:\n  app:\n    diff:\n      generated: [\"gen/**\"]\n      context: 4\n      relaxed-context: 6\nowners:\n  other:\n    diff:\n      context: 2\n",
        );
        let diff = ["gen/a.rs", "src/b.rs"]
            .map(|path| {
                format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-let a = 1;\n+let a = 2;\n")
            })
            .concat();

        let view = view_in(root.path(), "acme/app", Ok(Some(diff)));

        let notes = view.repos[0].notes.as_ref().unwrap();
        let hidden: Vec<(&str, bool)> = notes
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.hidden))
            .collect();
        assert_eq!((notes.context, notes.relaxed_context), (4, 6));
        assert_eq!(hidden, [("gen/a.rs", true), ("src/b.rs", false)]);
        assert_eq!(settings_of(root.path(), "Other/unregistered").context, 2);
    }

    #[test]
    fn a_failed_read_keeps_its_repo_and_a_closed_pr_has_none() {
        let failed = view_of(
            "acme/app",
            Err(GhError::Transport("down".to_owned())),
            &Settings::defaults(),
        );
        let said: Vec<(&str, Option<&str>)> = failed
            .repos
            .iter()
            .map(|repo| (repo.repo.as_str(), repo.error.as_deref()))
            .collect();

        assert_eq!(said, [("acme/app", Some("GitHub request failed: down"))]);
        assert_eq!(
            view_of("acme/app", Ok(None), &Settings::defaults()),
            DiffView::default()
        );
    }
}
