//! The wire's step list, cut to the steps the work owes and stripped of control characters.

use ob_gui_api::{StepCheck, StepList, StepMark, StepResult, StepRow};
use ob_proto::gui::{StateSteps, StepStatus};

use crate::key::plain;

const fn mark(status: StepStatus) -> Option<StepMark> {
    match status {
        StepStatus::Pending | StepStatus::Unknown => Some(StepMark::Pending),
        StepStatus::Running => Some(StepMark::Running),
        StepStatus::Done => Some(StepMark::Done),
        StepStatus::Failed => Some(StepMark::Failed),
        StepStatus::Skipped => Some(StepMark::Skipped),
        StepStatus::NotNeeded => None,
    }
}

#[must_use]
pub fn step_list(steps: &StateSteps) -> StepList {
    StepList {
        done: steps.done,
        total: steps.total,
        rows: steps
            .list
            .iter()
            .filter_map(|step| {
                Some(StepRow {
                    label: plain(&step.label),
                    ci: step.key == "ci",
                    mark: mark(step.state)?,
                    detail: step.reason.as_deref().map(plain),
                    checks: step
                        .checks
                        .iter()
                        .map(|check| StepCheck {
                            command: plain(&check.command),
                            result: match (check.refused, check.passed) {
                                (true, _) => StepResult::Refused,
                                (false, true) => StepResult::Passed,
                                (false, false) => StepResult::Failed,
                            },
                        })
                        .collect(),
                })
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn only_the_owed_steps_are_listed_with_their_detail() {
        let wire: StateSteps = serde_json::from_value(serde_json::json!({
            "headline": "1 of 2 · checks", "done": 1, "total": 2,
            "list": [
                {"key": "plan", "label": "plan", "state": "done"},
                {"key": "baseline", "label": "baseline benchmark", "state": "not-needed", "reason": "none owed"},
                {"key": "checks", "label": "checks", "state": "failed", "reason": "failing\nlint",
                 "checks": [{"command": "cargo\nclippy", "passed": false},
                            {"command": "cargo test --workspace", "passed": false, "refused": true}]},
                {"key": "ci", "label": "CI", "state": "pending"}
            ]
        }))
        .expect("steps parse");

        let list = step_list(&wire);
        let rows: Vec<_> = list
            .rows
            .iter()
            .map(|row| (row.label.as_str(), row.ci, row.mark, row.detail.as_deref()))
            .collect();

        assert_eq!(
            list.rows[1].checks,
            [
                StepCheck {
                    command: "cargoclippy".to_owned(),
                    result: StepResult::Failed
                },
                StepCheck {
                    command: "cargo test --workspace".to_owned(),
                    result: StepResult::Refused
                }
            ]
        );
        assert_eq!(
            (list.count().as_str(), rows),
            (
                "1/2",
                vec![
                    ("plan", false, StepMark::Done, None),
                    ("checks", false, StepMark::Failed, Some("failinglint")),
                    ("CI", true, StepMark::Pending, None),
                ]
            )
        );
    }
}
