//! Where a change is on its way to release: ordered steps, each with only the state its evidence shows.
//!
//! [`Evidence`] is about one commit, so the same model serves a repo's next release and a single merge.

use serde::Serialize;

use crate::{ReleaseSection, Start};

/// A stage on the way to release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StepKind {
    Merged,
    Ci,
    Tag,
    Build,
    /// A person's approval before production.
    Approval,
    Staging,
    Production,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StepState {
    /// Nothing shows it happened.
    #[default]
    NotReached,
    Running,
    /// It waits for a person.
    Waiting,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Step {
    pub kind: StepKind,
    pub state: StepState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// What GitHub shows about the commit being released.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evidence {
    /// Merged PRs waiting; at least this many when `more`.
    pub merged: usize,
    pub more: bool,
    /// The release tag on the commit.
    pub tag: Option<String>,
    /// Every check but the release workflow.
    pub ci: StepState,
    /// The release workflow's newest run.
    pub run: StepState,
    /// A job of that run has passed.
    pub passed: bool,
    /// The newest deployment to the staging environment.
    pub staging: StepState,
    /// The newest deployment to the production environment.
    pub production: StepState,
}

const fn step(kind: StepKind, state: StepState) -> Step {
    Step {
        kind,
        state,
        detail: None,
    }
}

fn tag_step(start: Start, tag: Option<&str>) -> Step {
    let (state, detail) = match (tag, start) {
        (Some(tag), _) => (StepState::Done, Some(tag.to_owned())),
        (None, Start::PushTag) => (StepState::NotReached, Some("You push it".to_owned())),
        (None, _) => (StepState::NotReached, None),
    };

    Step {
        kind: StepKind::Tag,
        state,
        detail,
    }
}

fn deployed(evidence: &Evidence) -> bool {
    evidence.staging != StepState::NotReached
        || matches!(
            evidence.production,
            StepState::Running | StepState::Done | StepState::Failed
        )
}

fn build(evidence: &Evidence) -> StepState {
    match (evidence.run, evidence.tag.is_some()) {
        // a deployment of the commit needed its build
        _ if deployed(evidence) => StepState::Done,
        // a run can stop for approval before it has built anything
        (StepState::Waiting, _) if evidence.passed => StepState::Done,
        // no job has passed yet, or a finished run tagged nothing
        (StepState::Waiting, _) | (StepState::Done, false) => StepState::NotReached,
        (run, _) => run,
    }
}

const fn approval(evidence: &Evidence) -> StepState {
    match (evidence.run, evidence.production) {
        (StepState::Waiting, _) | (_, StepState::Waiting) => StepState::Waiting,
        (_, StepState::Running | StepState::Done | StepState::Failed) => StepState::Done,
        _ => StepState::NotReached,
    }
}

/// An every-merge repo with no deployments releases by its workflow run.
fn production(start: Start, staged: bool, evidence: &Evidence) -> StepState {
    match (evidence.production, start) {
        (StepState::NotReached, Start::EveryMerge)
            if !staged && evidence.run != StepState::Waiting =>
        {
            evidence.run
        }
        (StepState::Waiting, _) => StepState::NotReached,
        (production, _) => production,
    }
}

/// Puts a failed release run on the first release step it left unfinished, unless a step already shows it.
fn with_failed_run(steps: Vec<Step>, run: StepState) -> Vec<Step> {
    let release = |step: &Step| !matches!(step.kind, StepKind::Merged | StepKind::Ci);
    let shown = steps
        .iter()
        .any(|step| release(step) && step.state == StepState::Failed);
    let stopped = (run == StepState::Failed && !shown)
        .then(|| {
            steps.iter().position(|step| {
                release(step) && step.kind != StepKind::Approval && step.state != StepState::Done
            })
        })
        .flatten();

    steps
        .into_iter()
        .enumerate()
        .map(|(at, step)| match stopped {
            Some(stopped) if stopped == at => Step {
                state: StepState::Failed,
                ..step
            },
            _ => step,
        })
        .collect()
}

/// The steps of the repo's release style, in order; none for a repo that does not release.
#[must_use]
pub fn steps(config: &ReleaseSection, evidence: &Evidence) -> Vec<Step> {
    let Some(start) = config.start else {
        return Vec::new();
    };
    let tagged = start != Start::EveryMerge;
    let more = if evidence.more { "+" } else { "" };
    let merged = Step {
        detail: Some(format!("{}{more} merged", evidence.merged)),
        ..step(
            StepKind::Merged,
            if evidence.merged > 0 {
                StepState::Done
            } else {
                StepState::NotReached
            },
        )
    };

    let shown = [
        Some(merged),
        Some(step(StepKind::Ci, evidence.ci)),
        tagged.then(|| tag_step(start, evidence.tag.as_deref())),
        (tagged && config.workflow.is_some()).then(|| step(StepKind::Build, build(evidence))),
        config
            .ask_before_production
            .then(|| step(StepKind::Approval, approval(evidence))),
        config
            .staging_environment
            .as_ref()
            .map(|_| step(StepKind::Staging, evidence.staging)),
        Some(step(
            StepKind::Production,
            production(start, config.staging_environment.is_some(), evidence),
        )),
    ]
    .into_iter()
    .flatten()
    .collect();

    with_failed_run(shown, evidence.run)
}
