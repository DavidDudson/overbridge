//! What the workspace's files say for its step list, beside the progress bar's facts.

use std::path::Path;

use ob_proto::gui::{StateStep, StateSteps, StepCheck, StepStatus};
use ob_proto::state_view::{Record, StateError, Workspaces};
use ob_state::{
    CheckResult, EndMark, Evidence, KindWords, Step, StepFacts, StepKey, StepNotes, StepRecord,
    StepState, Steps, UserReview, WorkKind,
};
use serde_json::Value;

/// Where the facts are read from.
pub(crate) struct Sources<'a> {
    pub meta: &'a Path,
    pub ws: &'a str,
    /// The workspace's `top` cache: its title and the items its PRs name.
    pub top: Option<&'a Value>,
    /// The worklist cache: the labels of the open items.
    pub work: Option<&'a Value>,
    /// `state.json`.
    pub state: &'a Value,
    pub kinds: &'a [KindWords],
}

fn read_json(file: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

fn list<'a>(value: Option<&'a Value>, key: &str) -> impl Iterator<Item = &'a Value> {
    value
        .and_then(|held| held.get(key))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

impl Sources<'_> {
    fn record(&self) -> Result<Option<Record<'_>>, StateError> {
        Workspaces::of(self.state)?.record(self.ws)
    }

    /// Whether the worklist row is an item the workspace works on: its repo's claimed branch starts with the id. The top
    /// cache's item links name no repo and list the parents too, so they do not count.
    fn works_on(claims: &[(&str, Option<&str>)], row: &Value) -> bool {
        let Some(id) = text(row, "id") else {
            return false;
        };
        let of_row = |repo: &str| {
            text(row, "repo") == Some(repo)
                || list(Some(row), "repos").any(|each| each.as_str() == Some(repo))
        };

        claims
            .iter()
            .filter(|(repo, _)| of_row(repo))
            .filter_map(|(_, branch)| branch.and_then(|branch| branch.rsplit('/').next()))
            .any(|slug| {
                slug.get(..id.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case(id))
                    && slug
                        .get(id.len()..)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
            })
    }

    fn kind(&self, claims: &[(&str, Option<&str>)]) -> WorkKind {
        let rows: Vec<&Value> = list(self.work, "rows")
            .filter(|row| Self::works_on(claims, row))
            .collect();
        let labels: Vec<&str> = rows
            .iter()
            .flat_map(|row| list(Some(row), "labels"))
            .filter_map(Value::as_str)
            .collect();
        let title = rows
            .iter()
            .find_map(|row| text(row, "title"))
            .or_else(|| self.top.and_then(|held| text(held, "title")))
            .unwrap_or_default();

        WorkKind::of(&labels, title, self.kinds)
    }

    fn end(record: Option<Record<'_>>) -> Option<EndMark> {
        let mark = record?.fields().get("cleanup")?;

        Some(EndMark {
            reason: text(mark, "reason")?.to_owned(),
            follow_ups: list(Some(mark), "items").count(),
        })
    }

    fn user_review(&self, record: Option<Record<'_>>) -> UserReview {
        if ob_proto::state::review_approved(self.state, self.ws, None) {
            UserReview::Approved
        } else if record.is_some_and(|record| {
            record
                .fields()
                .get("localReview")
                .is_some_and(|mark| !mark.is_null())
        }) {
            UserReview::Waiting
        } else {
            UserReview::NotAsked
        }
    }

    fn proposal_pending(&self) -> bool {
        let batch = read_json(&self.meta.join("propose").join(format!("{}.json", self.ws)));

        list(batch.as_ref(), "proposals")
            .any(|each| matches!(text(each, "status"), Some("pending" | "changed")))
    }

    pub(crate) fn facts(&self) -> Result<StepFacts, StateError> {
        let record = self.record()?;
        let claims = record
            .map(Record::claims)
            .transpose()?
            .unwrap_or_default()
            .into_iter()
            .map(|claim| Ok((claim.repo(), claim.branch()?)))
            .collect::<Result<Vec<_>, StateError>>()?;
        let progress = self.meta.join("progress").join(format!("{}.json", self.ws));
        let local = read_json(&progress).unwrap_or_default();

        Ok(StepFacts {
            notes: StepNotes::default(),
            kind: self.kind(&claims),
            end: Self::end(record),
            record: StepRecord::in_facts(&local),
            evidence: Evidence::in_facts(&local),
            user_review: self.user_review(record),
            proposal_pending: self.proposal_pending(),
        })
    }
}

const fn status(state: StepState) -> StepStatus {
    match state {
        StepState::Pending => StepStatus::Pending,
        StepState::Running => StepStatus::Running,
        StepState::Done => StepStatus::Done,
        StepState::Failed => StepStatus::Failed,
        StepState::Skipped => StepStatus::Skipped,
        StepState::NotNeeded => StepStatus::NotNeeded,
    }
}

fn name_of(named: &impl serde::Serialize) -> String {
    serde_json::to_value(named)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The recorded checks sit on the checks step, when the work owes one.
fn checks_of_step(step: &Step, notes: &StepNotes) -> Vec<StepCheck> {
    match (step.key, step.state) {
        (StepKey::Checks, state) if state != StepState::NotNeeded => notes
            .checks
            .iter()
            .map(|check| StepCheck {
                command: check.command.clone(),
                passed: check.result == CheckResult::Passed,
                refused: check.result == CheckResult::Refused,
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn wire(steps: &Steps, notes: &StepNotes) -> StateSteps {
    let count = |number: usize| u32::try_from(number).unwrap_or(u32::MAX);

    StateSteps {
        headline: steps.headline(),
        done: count(steps.done()),
        total: count(steps.total()),
        current: steps.current().as_ref().map(name_of),
        list: steps
            .list()
            .iter()
            .map(|step| StateStep {
                key: name_of(&step.key),
                label: step.key.label().to_owned(),
                state: status(step.state),
                reason: step.reason.clone(),
                checks: checks_of_step(step, notes),
            })
            .collect(),
    }
}
