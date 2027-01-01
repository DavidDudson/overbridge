//! The PRs every active workspace claims, by repo.
//!
//! One call of the PR batch reads a repo's claimed PRs together, so a refresh of one fills the rest
//! of the repo. A claim names its PR and, when its branch sits in a stack of several layers that
//! includes the PR, every layer's PR.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use ob_stacks::{Stack, containing, display_stacks};

/// How long one read of the state and the stack catalogs serves every repo.
pub(crate) const CLAIMED_TTL_MS: u64 = 5_000;

/// Keyed by lower-cased `owner/name`.
pub(crate) type ClaimedMap = BTreeMap<String, BTreeSet<u64>>;

/// Adds the other layers' PRs when the branch is in a stack of several that holds the PR.
fn claim_prs(pr: u64, branch: Option<&str>, stacks: &[Stack]) -> BTreeSet<u64> {
    let layers = branch
        .and_then(|name| containing(stacks, name))
        .map_or(&[][..], |stack| stack.layers.as_slice());
    let numbers: Vec<u64> = layers.iter().filter_map(|layer| layer.pr).collect();
    let mut out = BTreeSet::from([pr]);
    if numbers.len() > 1 && numbers.contains(&pr) {
        out.extend(numbers);
    }

    out
}

/// Every claimed PR of every workspace that is not iceboxed, by the `owner/name` of its repo.
///
/// A repo that is not registered and a catalog that fails read as nothing. A damaged state gives
/// none.
#[must_use]
pub(crate) fn claimed_by_repo(root: &Path, meta: &Path) -> Option<ClaimedMap> {
    let state = crate::state_read::known(meta)?;
    let slugs: BTreeMap<String, String> = ob_config::registry(root).into_iter().collect();
    let mut catalogs: BTreeMap<String, Vec<Stack>> = BTreeMap::new();
    let mut out = ClaimedMap::new();

    for workspace in state.workspaces.values().filter(|ws| ws.iceboxed.is_none()) {
        for (repo, claim) in &workspace.repos {
            let (Some(pr), Some(slug)) = (claim.pr, slugs.get(repo)) else {
                continue;
            };
            let stacks = catalogs
                .entry(repo.clone())
                .or_insert_with(|| display_stacks(root, repo).unwrap_or_default());
            out.entry(slug.clone()).or_default().extend(claim_prs(
                pr,
                claim.branch.as_deref(),
                stacks,
            ));
        }
    }

    Some(out)
}

/// Reads the claims at most once per `ttl_ms`, whatever the repo asked for.
pub(crate) struct ClaimedCache {
    load: Box<dyn Fn() -> Option<ClaimedMap> + Send + Sync>,
    now: Arc<dyn Fn() -> u64 + Send + Sync>,
    ttl_ms: u64,
    held: Mutex<Option<(u64, ClaimedMap)>>,
}

impl std::fmt::Debug for ClaimedCache {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("ClaimedCache")
            .field("ttl_ms", &self.ttl_ms)
            .finish_non_exhaustive()
    }
}

impl ClaimedCache {
    /// `now` is in ms.
    #[must_use]
    pub(crate) fn new(
        load: impl Fn() -> Option<ClaimedMap> + Send + Sync + 'static,
        now: Arc<dyn Fn() -> u64 + Send + Sync>,
        ttl_ms: u64,
    ) -> Self {
        Self {
            load: Box::new(load),
            now,
            ttl_ms,
            held: Mutex::new(None),
        }
    }

    /// `slug` is `owner/name` in any case; the PRs are ascending.
    #[must_use]
    pub(crate) fn of(&self, slug: &str) -> Vec<u64> {
        let now = (self.now)();
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let fresh = held
            .as_ref()
            .is_some_and(|(at, _)| now.saturating_sub(*at) < self.ttl_ms);
        if !fresh {
            // an unreadable state keeps the last claims, and is read again when there are none
            match (self.load)() {
                Some(all) => *held = Some((now, all)),
                None => *held = held.take().map(|(_, all)| (now, all)),
            }
        }

        held.as_ref()
            .and_then(|(_, all)| all.get(&slug.to_lowercase()))
            .map_or_else(Vec::new, |set| set.iter().copied().collect())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use ob_stacks::Layer;
    use rstest::rstest;

    use super::*;

    fn layer(branch: &str, pr: Option<u64>) -> Layer {
        Layer {
            branch: branch.to_owned(),
            pr,
        }
    }

    fn stack(layers: Vec<Layer>) -> Stack {
        Stack {
            number: None,
            trunk: "main".to_owned(),
            layers,
        }
    }

    #[rstest]
    #[case::alone(5, Some("solo"), vec![], vec![5])]
    #[case::whole_stack(
        2,
        Some("b"),
        vec![stack(vec![layer("a", Some(1)), layer("b", Some(2)), layer("c", Some(3))])],
        vec![1, 2, 3]
    )]
    #[case::stack_without_the_claimed_pr(
        9,
        Some("b"),
        vec![stack(vec![layer("a", Some(1)), layer("b", Some(2))])],
        vec![9]
    )]
    #[case::single_layer(
        4,
        Some("a"),
        vec![stack(vec![layer("a", Some(4))])],
        vec![4]
    )]
    #[case::no_branch(
        4,
        None,
        vec![stack(vec![layer("a", Some(4)), layer("b", Some(5))])],
        vec![4]
    )]
    fn a_claim_covers_its_stack(
        #[case] pr: u64,
        #[case] branch: Option<&str>,
        #[case] stacks: Vec<Stack>,
        #[case] want: Vec<u64>,
    ) {
        assert_eq!(
            claim_prs(pr, branch, &stacks)
                .into_iter()
                .collect::<Vec<_>>(),
            want
        );
    }

    #[test]
    fn claims_are_read_once_per_window_for_every_repo() {
        let clock = Arc::new(AtomicU64::new(0));
        let reads = Arc::new(AtomicU64::new(0));
        let counted = Arc::clone(&reads);
        let aged = Arc::clone(&clock);
        let cache = ClaimedCache::new(
            move || {
                let nth = counted.fetch_add(1, Ordering::SeqCst);
                (nth < 2).then(|| ClaimedMap::from([("o/r".to_owned(), BTreeSet::from([3, 1]))]))
            },
            Arc::new(move || aged.load(Ordering::SeqCst)),
            CLAIMED_TTL_MS,
        );

        assert_eq!(cache.of("O/R"), vec![1, 3]);
        assert_eq!(cache.of("o/other"), Vec::<u64>::new());
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        clock.store(CLAIMED_TTL_MS, Ordering::SeqCst);
        assert_eq!(cache.of("o/r"), vec![1, 3]);
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        clock.store(2 * CLAIMED_TTL_MS, Ordering::SeqCst);
        assert_eq!(
            cache.of("o/r"),
            vec![1, 3],
            "an unreadable state keeps the claims"
        );
        assert_eq!(reads.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn a_failed_first_read_is_not_cached() {
        let reads = AtomicU64::new(0);
        let cache = ClaimedCache::new(
            move || {
                (reads.fetch_add(1, Ordering::SeqCst) > 0)
                    .then(|| ClaimedMap::from([("o/r".to_owned(), BTreeSet::from([3]))]))
            },
            Arc::new(|| 0),
            CLAIMED_TTL_MS,
        );

        assert_eq!(cache.of("o/r"), Vec::<u64>::new());
        assert_eq!(cache.of("o/r"), vec![3]);
    }
}
