//! Feedback loops: each time the work came back to the agent in a fix stage.

use std::array;

use crate::record::Record;

/// The fix stages, in the order a loop's kind indexes them.
pub(crate) const FIX_STAGES: [&str; 5] =
    ["check-fix", "review-fix", "ci-fix", "ai-fix", "human-fix"];

/// Back in a fix stage sooner than this is the same loop: history recorded by several
/// disagreeing writers flickers.
const SAME_LOOP_MS: f64 = 30_000.0;

/// One loop: when it began, and its place in [`FIX_STAGES`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Loop {
    pub at: f64,
    pub kind: usize,
}

/// A workspace's loops, oldest first.
#[derive(Debug, Clone, Default)]
pub(crate) struct Loops {
    /// Whether any stage was recorded: without one, zero loops says nothing.
    pub staged: bool,
    pub all: Vec<Loop>,
}

impl Loops {
    /// Only the loops that began at or after `since`.
    pub(crate) fn since(self, since: f64) -> Self {
        Self {
            all: self.all.into_iter().filter(|one| one.at >= since).collect(),
            ..self
        }
    }
}

#[derive(Default)]
struct Walk {
    /// The fix stage the workspace is in.
    open: Option<usize>,
    /// When each fix stage was last left.
    left: [Option<f64>; FIX_STAGES.len()],
}

impl Walk {
    /// The workspace is in `stage` from `at`: the loop this starts, if any.
    fn enter(&mut self, stage: Option<&str>, at: f64) -> Option<Loop> {
        let next = stage.and_then(|stage| FIX_STAGES.iter().position(|fix| *fix == stage));
        if next == self.open {
            return None;
        }
        if let Some(left) = self.open.and_then(|kind| self.left.get_mut(kind)) {
            *left = Some(at);
        }
        self.open = next;

        let kind = next?;
        let back = self.left.get(kind).copied().flatten();
        back.is_none_or(|left| at - left >= SAME_LOOP_MS)
            .then_some(Loop { at, kind })
    }
}

/// The loops of `records`; the records need not be sorted.
pub(crate) fn of(records: &[&Record]) -> Loops {
    let mut marks: Vec<(f64, Option<&str>)> = records
        .iter()
        .filter_map(|rec| {
            if let Record::Stage(stage) = rec {
                Some((stage.at, Some(stage.stage.as_str())))
            } else if let Record::Removed(gone) = rec {
                Some((gone.at, None))
            } else {
                None
            }
        })
        .collect();
    marks.sort_by(|left, right| left.0.total_cmp(&right.0));

    let staged = marks.iter().any(|(_, stage)| stage.is_some());
    let all = marks
        .into_iter()
        .scan(Walk::default(), |walk, (at, stage)| {
            // a removal ends the workspace: the next one by this name has left nothing
            if stage.is_none() {
                *walk = Walk::default();
            }
            Some(walk.enter(stage, at))
        })
        .flatten()
        .collect();

    Loops { staged, all }
}

/// How many of each kind `loops` holds.
pub(crate) fn tally<'a>(loops: impl IntoIterator<Item = &'a Loop>) -> [f64; FIX_STAGES.len()] {
    loops
        .into_iter()
        .fold(array::from_fn(|_| 0.0), |mut tally, one| {
            if let Some(count) = tally.get_mut(one.kind) {
                *count += 1.0;
            }
            tally
        })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn records(marks: &[(u32, &str)]) -> Vec<Record> {
        marks
            .iter()
            .map(|(secs, stage)| {
                let at = u64::from(*secs) * 1000;
                let line = if *stage == "removed" {
                    format!(r#"{{"kind":"removed","at":{at}}}"#)
                } else {
                    format!(r#"{{"kind":"stage","at":{at},"stage":"{stage}"}}"#)
                };
                serde_json::from_str(&line).unwrap()
            })
            .collect()
    }

    #[rstest]
    #[case::repeated_records_are_one(&[(0, "ci-fix"), (100, "ci-fix")], &[0])]
    #[case::re_entry_counts(&[(0, "ci-fix"), (10, "ci"), (40, "ci-fix")], &[0, 40])]
    #[case::a_flicker_is_one(&[(0, "check-fix"), (1, "plan"), (2, "check-fix"), (31, "plan"), (60, "check-fix")], &[0])]
    #[case::each_kind_counts_alone(&[(0, "ci-fix"), (1, "ai-fix"), (2, "ci-fix")], &[0, 1])]
    #[case::a_removal_starts_over(&[(0, "ci-fix"), (1, "removed"), (2, "ci-fix")], &[0, 2])]
    #[case::other_stages_are_none(&[(0, "plan"), (50, "ci")], &[])]
    fn counts_entries_into_a_fix_stage(#[case] marks: &[(u32, &str)], #[case] want: &[u32]) {
        let records = records(marks);
        let got: Vec<f64> = of(&records.iter().collect::<Vec<_>>())
            .all
            .iter()
            .map(|one| one.at)
            .collect();

        assert_eq!(
            got,
            want.iter()
                .map(|secs| f64::from(*secs) * 1000.0)
                .collect::<Vec<_>>()
        );
    }
}
