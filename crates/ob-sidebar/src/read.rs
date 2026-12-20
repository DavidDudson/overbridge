//! What the pane reads each poll, as pure rules over what was read (`readLimits` of `src/limits.ts`, `recentlyFinished` of
//! `src/cleanup-log.ts`, `finishOf` and `createFinisher` of `src/finish.ts`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::BuildHasher;

use serde_json::{Map, Value};

use crate::entry::Finish;
use crate::finished::Finished;
use crate::limits::{Limit, Limits};

/// The most records listed under the cards.
const RECENTLY_FINISHED_MAX: usize = 5;
/// How long one sidebar trusts a finish check, or a failed one, before running git again.
const FINISH_RECHECK_MS: f64 = 30_000.0;
const REMOVED: &str = "removed";

fn number(map: &Map<String, Value>, key: &str) -> Option<f64> {
    map.get(key).and_then(Value::as_f64)
}

fn limit(raw: Option<&Value>) -> Option<Limit> {
    let map = raw?.as_object()?;

    Some(Limit {
        pct: number(map, "pct")?,
        resets_at: number(map, "resetsAt")?,
    })
}

/// The limits in the text of `limits.json`; none when it is not a JSON object.
#[must_use]
pub fn parse_limits(text: &str) -> Option<Limits> {
    let value: Value = serde_json::from_str(text).ok()?;
    let map = value.as_object()?;

    Some(Limits {
        at: number(map, "at").unwrap_or(0.0),
        five_hour: limit(map.get("fiveHour")),
        weekly: limit(map.get("weekly")),
    })
}

/// The last removals still gone, newest first and one per workspace.
#[must_use]
pub fn recently_finished<S: BuildHasher>(
    log: &[Finished],
    live: &HashSet<String, S>,
) -> Vec<Finished> {
    let mut seen: HashSet<&str> = HashSet::new();

    log.iter()
        .rev()
        .filter(|record| record.outcome.as_deref() == Some(REMOVED) && !live.contains(&record.ws))
        .filter(|record| seen.insert(record.ws.as_str()))
        .take(RECENTLY_FINISHED_MAX)
        .cloned()
        .collect()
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

/// Judges each stopped workspace, memoised per workspace for thirty seconds since it runs git.
#[derive(Debug, Default)]
pub struct Finisher {
    memos: HashMap<String, (f64, Option<Finish>)>,
}

impl Finisher {
    /// The verdicts of `stopped` at `now`. `facts` reads one workspace, or none when git cannot read it; such a workspace
    /// gets no verdict until the next recheck.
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
