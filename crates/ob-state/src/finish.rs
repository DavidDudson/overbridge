//! Whether a stopped agent finished, over what git said of its work.

use std::collections::BTreeMap;

use serde::Deserialize;

/// How long one reader trusts a finish check, or a failed one, before running git again.
const FINISH_RECHECK_MS: f64 = 30_000.0;

/// A stopped agent's verdict: finished, or stalled with work left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Finish {
    Finished,
    Stalled,
}

/// What decides whether a stopped agent finished.
#[derive(Debug, Clone, Copy, Default)]
pub struct FinishFacts {
    /// No uncommitted, stashed or unpushed work.
    pub clean: bool,
    /// Every claimed PR is open or merged.
    pub landed: bool,
    /// A claimed branch holds commits past its default branch.
    pub ahead: bool,
    pub open_proposals: u32,
}

/// Finished when everything is pushed and either the PRs are open or merged, or there are no commits to raise one for.
#[must_use]
pub const fn finish_of(facts: &FinishFacts) -> Finish {
    if facts.clean && facts.open_proposals == 0 && (facts.landed || !facts.ahead) {
        Finish::Finished
    } else {
        Finish::Stalled
    }
}

/// The verdict that stands: unpushed work is `expected` while a check runs or a local review waits.
#[must_use]
pub fn standing(finish: Option<Finish>, expected: bool) -> Option<Finish> {
    finish.filter(|found| !(expected && *found == Finish::Stalled))
}

/// Judges each stopped workspace, memoised per workspace for thirty seconds since it runs git.
#[derive(Debug, Default)]
pub struct Finisher {
    memos: BTreeMap<String, (f64, Option<Finish>)>,
}

impl Finisher {
    /// The verdicts of `stopped` at `now`. `facts` reads one workspace, or none when git cannot
    /// read it; such a workspace gets no verdict until the next recheck.
    pub fn judge(
        &mut self,
        stopped: &[String],
        now: f64,
        facts: impl Fn(&str) -> Option<FinishFacts>,
    ) -> BTreeMap<String, Finish> {
        let mut verdicts = BTreeMap::new();

        for ws in stopped {
            let fresh = self
                .memos
                .get(ws)
                .filter(|(at, _)| now - at < FINISH_RECHECK_MS);
            let finish = if let Some((_, finish)) = fresh {
                *finish
            } else {
                let finish = facts(ws).map(|read| finish_of(&read));

                self.memos.insert(ws.clone(), (now, finish));
                finish
            };

            if let Some(finish) = finish {
                verdicts.insert(ws.clone(), finish);
            }
        }

        self.memos.retain(|ws, _| stopped.contains(ws));
        verdicts
    }
}
