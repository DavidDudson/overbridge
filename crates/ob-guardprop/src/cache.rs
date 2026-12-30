//! Patch outcomes under one config, so an unchanged proposal runs no git on the next view build.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::failure::Failure;
use crate::patch::Applied;

type Outcome = Result<Applied, Failure>;

/// Keyed by patch text; a new config drops every entry.
#[derive(Debug, Default)]
struct Held {
    config: String,
    outcomes: HashMap<String, Outcome>,
}

/// Locks only to look up and to store, so no caller waits on another's git run.
#[derive(Debug, Default)]
pub struct PatchCache(Mutex<Held>);

impl PatchCache {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lookup(&self, config: &str, patch: &str) -> Option<Outcome> {
        let mut held = self.held();

        if held.config != config {
            held.outcomes.clear();
            config.clone_into(&mut held.config);
        }

        held.outcomes.get(patch).cloned()
    }

    /// An outcome git never finished is not kept, so the next call runs it again.
    pub(crate) fn outcome(
        &self,
        config: &str,
        patch: &str,
        run: impl FnOnce(&str, &str) -> Outcome,
    ) -> Outcome {
        if let Some(found) = self.lookup(config, patch) {
            return found;
        }
        let made = run(config, patch);

        if !made.as_ref().is_err_and(|failure| failure.unfinished) {
            let mut held = self.held();

            if held.config == config {
                held.outcomes.insert(patch.to_owned(), made.clone());
            }
        }

        made
    }

    pub(crate) fn keep_only(&self, patches: &[&str]) {
        self.held()
            .outcomes
            .retain(|patch, _outcome| patches.contains(&patch.as_str()));
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[expect(clippy::unnecessary_wraps, reason = "a row of the outcome table")]
    fn applied() -> Outcome {
        Ok(Applied {
            text: "after".to_owned(),
            diff: "diff".to_owned(),
        })
    }

    fn refused() -> Outcome {
        Err(Failure::new("does not apply"))
    }

    fn unfinished() -> Outcome {
        Err(Failure::unfinished("timed out"))
    }

    #[rstest]
    #[case::same_pair(applied, &[("a", "p"), ("a", "p")], 1)]
    #[case::refusal_is_kept(refused, &[("a", "p"), ("a", "p")], 1)]
    #[case::unfinished_runs_again(unfinished, &[("a", "p"), ("a", "p")], 2)]
    #[case::config_changed(applied, &[("a", "p"), ("b", "p"), ("a", "p")], 3)]
    #[case::another_patch(applied, &[("a", "p"), ("a", "q"), ("a", "p")], 2)]
    fn runs_once_per_unchanged_pair(
        #[case] outcome: fn() -> Outcome,
        #[case] calls: &[(&str, &str)],
        #[case] want: u32,
    ) {
        let cache = PatchCache::default();
        let mut runs = 0;

        for (config, patch) in calls {
            let got = cache.outcome(config, patch, |_, _| {
                runs = 1_u32.saturating_add(runs);
                outcome()
            });

            assert_eq!(got, outcome());
        }

        assert_eq!(runs, want);
    }

    #[test]
    fn a_closed_proposal_is_forgotten() {
        let cache = PatchCache::default();
        let mut runs = 0;
        let mut ask = |cache: &PatchCache| {
            drop(cache.outcome("a", "p", |_, _| {
                runs = 1_u32.saturating_add(runs);
                applied()
            }));
        };

        ask(&cache);
        cache.keep_only(&[]);
        ask(&cache);

        assert_eq!(runs, 2);
    }
}
