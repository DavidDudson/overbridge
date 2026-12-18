//! `GET /pr-context?repo=&pr=[&fresh=1]` answered in obd (port of the route in `src/server.ts`).
//!
//! The bundle store is `ob_gh::PrContextStore` over [`ob_gh::ContextReads`]: the shared item store and rate gate, the bundle files
//! under `<meta>/pr-context`, the CI log cache and the bare clones. The reply is `ContextReply` as JSON, always 200 (a bundle that could
//! not be built is `{ok:false, reason}`), or a 400 for a bad query. The route exists once `install` has built the store.

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use ob_gh::{ContextDeps, PrContextStore};
use serde_json::json;

use crate::gh_run::{Also, query_value};
use crate::handler::Reply;

/// The path of the route.
pub(crate) const ROUTE: &str = "/pr-context";

type Answering = Pin<Box<dyn Future<Output = Reply> + Send>>;

/// The store with its deps erased, so `Core` holds one type.
#[derive(Clone)]
pub struct ContextHandle {
    get: Arc<dyn Fn(String, u64, bool) -> Answering + Send + Sync>,
    invalidate: Also,
}

impl std::fmt::Debug for ContextHandle {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("ContextHandle").finish_non_exhaustive()
    }
}

impl ContextHandle {
    /// The route over `store`.
    #[must_use]
    pub fn new<Deps: ContextDeps>(store: PrContextStore<Deps>) -> Self {
        let reader = store.clone();
        Self {
            get: Arc::new(move |slug, pr, fresh| {
                let store = reader.clone();
                Box::pin(async move {
                    let reply = store.get(&slug, pr, fresh).await;
                    Reply::json(200, &serde_json::to_value(reply).unwrap_or_default())
                })
            }),
            invalidate: Arc::new(move |slug, numbers| store.invalidate(slug, numbers)),
        }
    }

    /// Mark bundles stale after a write; how many it marked. `numbers` empty means every held bundle of the repo.
    #[must_use]
    pub fn invalidate(&self, slug: &str, numbers: &[u64]) -> usize {
        (self.invalidate)(slug, numbers)
    }
}

/// Where the bare clone of `slug` is: the registered repo whose origin it is.
#[must_use]
pub fn bare_of(root: &Path, slug: &str) -> Option<PathBuf> {
    let lowered = slug.to_lowercase();
    let (name, _) = ob_config::registry(root)
        .into_iter()
        .find(|(_, found)| *found == lowered)?;

    Some(root.join(".bare").join(format!("{name}.git")))
}

pub(crate) fn is_slug(text: &str) -> bool {
    let word = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    };
    text.split_once('/')
        .is_some_and(|(owner, name)| word(owner) && word(name))
}

/// The repo, PR number and `fresh` of a query; none when the repo or number is not valid.
#[must_use]
pub(crate) fn parse(query: Option<&str>) -> Option<(String, u64, bool)> {
    let repo = query_value(query, "repo").filter(|text| is_slug(text))?;
    let pr = query_value(query, "pr")?
        .parse::<u64>()
        .ok()
        .filter(|number| *number > 0)?;
    let fresh = query_value(query, "fresh").is_some_and(|text| text == "1");
    Some((repo, pr, fresh))
}

/// Answer one `GET /pr-context`.
pub(crate) async fn answer(handle: &ContextHandle, query: Option<&str>) -> Reply {
    match parse(query) {
        Some((repo, pr, fresh)) => (handle.get)(repo, pr, fresh).await,
        None => Reply::json(
            400,
            &json!({ "error": "pass repo=<owner/name> and pr=<number>" }),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case("repo=o%2Fr&pr=7", Some(("o/r", 7, false)))]
    #[case("pr=7&repo=o/r&fresh=1", Some(("o/r", 7, true)))]
    #[case("repo=o/r&pr=7&fresh=0", Some(("o/r", 7, false)))]
    #[case("repo=o/r&pr=0", None)]
    #[case("repo=o/r&pr=x", None)]
    #[case("repo=nope&pr=1", None)]
    #[case("pr=1", None)]
    fn the_query_names_a_pr(#[case] query: &str, #[case] want: Option<(&str, u64, bool)>) {
        let want = want.map(|(repo, pr, fresh)| (repo.to_owned(), pr, fresh));
        assert_eq!(parse(Some(query)), want);
    }
}
