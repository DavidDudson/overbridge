//! Patch outcomes under one config, so an unchanged proposal runs no git on the next view build.

use std::collections::HashMap;

use crate::failure::Failure;
use crate::patch::Applied;

type Outcome = Result<Applied, Failure>;

/// Keyed by patch text; a new config drops every entry.
#[derive(Debug, Default)]
pub struct PatchCache {
    config: String,
    outcomes: HashMap<String, Outcome>,
}

impl PatchCache {
    /// An outcome git never finished is not kept, so the next call runs it again.
    pub(crate) fn outcome(
        &mut self,
        config: &str,
        patch: &str,
        run: impl FnOnce(&str, &str) -> Outcome,
    ) -> Outcome {
        if self.config != config {
            self.outcomes.clear();
            config.clone_into(&mut self.config);
        }
        if let Some(found) = self.outcomes.get(patch) {
            return found.clone();
        }
        let made = run(config, patch);

        if !made.as_ref().is_err_and(|failure| failure.unfinished) {
            self.outcomes.insert(patch.to_owned(), made.clone());
        }

        made
    }

    pub(crate) fn keep_only(&mut self, patches: &[&str]) {
        self.outcomes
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
        let mut cache = PatchCache::default();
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
        let mut cache = PatchCache::default();
        let mut runs = 0;
        let mut ask = |cache: &mut PatchCache| {
            drop(cache.outcome("a", "p", |_, _| {
                runs = 1_u32.saturating_add(runs);
                applied()
            }));
        };

        ask(&mut cache);
        cache.keep_only(&[]);
        ask(&mut cache);

        assert_eq!(runs, 2);
    }
}
