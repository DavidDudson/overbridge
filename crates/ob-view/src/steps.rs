//! What the workspace's files say for its step list, beside the progress bar's facts.

use std::path::Path;

use ob_proto::gui::{StateStep, StateSteps, StepStatus};
use ob_state::{
    EndMark, Evidence, KindWords, StepFacts, StepRecord, StepState, Steps, UserReview, WorkKind,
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
    fn record(&self) -> Option<&Value> {
        self.state.get("workspaces")?.get(self.ws)
    }

    /// The ids of the items the workspace works on: the ones its PR links name and the ones its branches start with.
    fn items(&self) -> Vec<String> {
        let linked = list(self.top, "links")
            .filter_map(|link| text(link.get("item")?, "id").map(str::to_owned));
        let claimed = self
            .record()
            .and_then(|record| record.get("repos")?.as_object())
            .into_iter()
            .flatten()
            .filter_map(|(_, claim)| ob_stacks::issue_of(text(claim, "branch")?))
            .map(|number| number.to_string());

        linked.chain(claimed).collect()
    }

    fn kind(&self) -> WorkKind {
        let items = self.items();
        let rows: Vec<&Value> = list(self.work, "rows")
            .filter(|row| text(row, "id").is_some_and(|id| items.iter().any(|item| item == id)))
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

    fn end(&self) -> Option<EndMark> {
        let mark = self.record()?.get("cleanup")?;

        Some(EndMark {
            reason: text(mark, "reason")?.to_owned(),
            follow_ups: list(Some(mark), "items").count(),
        })
    }

    fn user_review(&self) -> UserReview {
        if ob_proto::state::review_approved(self.state, self.ws, None) {
            UserReview::Approved
        } else if self.record().is_some_and(|record| {
            record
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

    pub(crate) fn facts(&self) -> StepFacts {
        let progress = self.meta.join("progress").join(format!("{}.json", self.ws));
        let local = read_json(&progress).unwrap_or_default();

        StepFacts {
            kind: self.kind(),
            end: self.end(),
            record: StepRecord::in_facts(&local),
            evidence: Evidence::in_facts(&local),
            user_review: self.user_review(),
            proposal_pending: self.proposal_pending(),
        }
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

pub(crate) fn wire(steps: &Steps) -> StateSteps {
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
            })
            .collect(),
    }
}
