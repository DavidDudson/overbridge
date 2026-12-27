use ob_action::{DiffView, RepoDiff};
use ob_cli::diff_settings::Settings;
use ob_gh::{DiffCache, GhClient, GhError, open_pr_diff};

use crate::diff_notes::notes_of;
use crate::handler::Reply;

pub(crate) const PATH: &str = "/view/pr-diff";

#[derive(Debug, Clone)]
pub(crate) struct PrDiffHandle {
    gh: GhClient,
    cache: DiffCache,
}

impl PrDiffHandle {
    pub(crate) fn new(gh: GhClient) -> Self {
        Self {
            gh,
            cache: DiffCache::default(),
        }
    }

    pub(crate) const fn gh(&self) -> &GhClient {
        &self.gh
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

fn view_of(repo: &str, read: Result<Option<String>, GhError>) -> DiffView {
    let (diff, error) = match read {
        Ok(None) => return DiffView::default(),
        Ok(Some(diff)) => (diff, None),
        Err(error) => (String::new(), Some(error.to_string())),
    };
    let notes = notes_of(&diff, Settings::defaults());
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

pub(crate) async fn answer(handle: &PrDiffHandle, query: Option<&str>) -> Reply {
    let Some((repo, number, since)) = named(query) else {
        return Reply::json(
            400,
            &serde_json::json!({ "error": "repo and number are needed" }),
        );
    };
    let read = open_pr_diff(&handle.gh, &handle.cache, repo, number, since).await;
    let repo = repo.to_owned();
    tokio::task::spawn_blocking(move || {
        Reply::json(
            200,
            &serde_json::to_value(view_of(&repo, read)).unwrap_or_default(),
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
    fn a_failed_read_keeps_its_repo_and_a_closed_pr_has_none() {
        let failed = view_of("acme/app", Err(GhError::Transport("down".to_owned())));
        let said: Vec<(&str, Option<&str>)> = failed
            .repos
            .iter()
            .map(|repo| (repo.repo.as_str(), repo.error.as_deref()))
            .collect();

        assert_eq!(said, [("acme/app", Some("GitHub request failed: down"))]);
        assert_eq!(view_of("acme/app", Ok(None)), DiffView::default());
    }
}
