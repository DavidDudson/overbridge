//! Why the watch messages a workspace, so each reason gets its own task.

use serde::{Deserialize, Serialize};

use crate::need::NeedKind;
use crate::nudge::NudgeLayer;
use crate::trigger::{Trigger, TriggerKind};

/// The kind of a reason. The order is the order of urgency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CauseKind {
    Conflict,
    Ci,
    Review,
}

/// One thing about one PR that a workspace has to act on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cause {
    pub kind: CauseKind,
    /// `owner/name`.
    pub repo: String,
    pub pr: u64,
}

/// The reasons the triggers armed on `repo#pr` give.
#[must_use]
pub fn causes_of_triggers(triggers: &[Trigger], repo: &str, pr: u64) -> Vec<Cause> {
    triggers
        .iter()
        .map(|trigger| Cause {
            kind: match trigger.kind {
                TriggerKind::Conflict => CauseKind::Conflict,
                TriggerKind::Ci => CauseKind::Ci,
                TriggerKind::Feedback => CauseKind::Review,
            },
            repo: repo.to_owned(),
            pr,
        })
        .collect()
}

/// The reasons a nudge gives; being behind or waiting on people asks for no task.
#[must_use]
pub fn causes_of_layers(layers: &[NudgeLayer], repo: &str) -> Vec<Cause> {
    layers
        .iter()
        .flat_map(|layer| {
            layer.needs.iter().filter_map(|need| {
                let kind = match need.kind {
                    NeedKind::Conflict => CauseKind::Conflict,
                    NeedKind::Ci => CauseKind::Ci,
                    NeedKind::Threads => CauseKind::Review,
                    NeedKind::Behind | NeedKind::Blocked => return None,
                };

                Some(Cause {
                    kind,
                    repo: repo.to_owned(),
                    pr: layer.pr,
                })
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::need::Need;

    #[test]
    fn a_nudge_gives_no_reason_for_behind_or_blocked() {
        let layers = [NudgeLayer {
            pr: 7,
            url: String::new(),
            needs: [NeedKind::Behind, NeedKind::Ci, NeedKind::Blocked]
                .map(|kind| Need {
                    kind,
                    key: String::new(),
                    text: String::new(),
                })
                .to_vec(),
        }];

        assert_eq!(
            causes_of_layers(&layers, "o/r"),
            [Cause {
                kind: CauseKind::Ci,
                repo: "o/r".to_owned(),
                pr: 7
            }]
        );
    }
}
