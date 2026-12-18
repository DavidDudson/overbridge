//! The progress bar of a workspace, from the files that say how far its work has got.
//!
//! A mirror of `workspaceProgress` in `src/progress.ts` over the top cache (`<meta>/top/<ws>.json`), the phase record
//! (`<meta>/phase/<ws>.json`) and the local facts (`<meta>/progress/<ws>.json`). A file that is missing or misshapen says
//! nothing, field by field, so the bar draws from the rest; with no PR it is the bar of the work before one.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use ob_proto::gui::{PrStatus, StateBarCell, StateProgress, TopLink};
use ob_state::{
    CheckOutcome, Decision, Layer, LocalFacts, LocalPhase, PhaseRecord, PrStatus as BarStatus,
    Progress, ProgressFacts, ProgressPr, ReviewFacts, Reviewer, ReviewerName, ReviewerState, bar,
    least_advanced, progress_of,
};
use serde::Serialize;
use serde_json::Value;

use crate::caches;

/// The version of `<meta>/progress/<ws>.json` this build reads checks from.
const LOCAL_FACTS_VERSION: u64 = 2;

fn read_json(file: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(file).ok()?).ok()
}

fn number(value: &Value, key: &str) -> Option<u64> {
    value.get(key)?.as_u64()
}

fn small(value: &Value, key: &str) -> Option<u32> {
    u32::try_from(number(value, key)?).ok()
}

/// The recorded phase; none when the file is missing, the phase is not one the bar knows, or the layer is out of range.
fn phase_record(meta: &Path, ws: &str) -> Option<PhaseRecord> {
    let raw = read_json(&meta.join("phase").join(format!("{ws}.json")))?;
    let phase = match raw.get("phase")?.as_str()? {
        "plan" => LocalPhase::Plan,
        "implement" => LocalPhase::Implement,
        "mob-review" => LocalPhase::MobReview,
        _ => return None,
    };
    let layer = raw.get("layer").and_then(|each| {
        let index = small(each, "n")?;
        let of = small(each, "of")?;

        (1..=of).contains(&index).then_some(Layer { index, of })
    });

    Some(PhaseRecord {
        phase,
        layer,
        at: number(&raw, "at").unwrap_or(0),
    })
}

fn outcome(value: &Value) -> Option<CheckOutcome> {
    value.as_object()?;

    Some(CheckOutcome {
        ok_at: number(value, "okAt"),
        fail_at: number(value, "failAt"),
    })
}

/// What the workspace's own checks and reviews found. A file of another version drops its checks, whose keys it cannot read.
fn local_facts(meta: &Path, ws: &str) -> LocalFacts {
    let Some(raw) = read_json(&meta.join("progress").join(format!("{ws}.json"))) else {
        return LocalFacts::default();
    };
    let checks = if number(&raw, "v") == Some(LOCAL_FACTS_VERSION) {
        raw.get("checks")
            .and_then(Value::as_object)
            .map_or_else(BTreeMap::new, |each| {
                each.iter()
                    .filter_map(|(key, value)| Some((key.clone(), outcome(value)?)))
                    .collect()
            })
    } else {
        BTreeMap::new()
    };
    let review = raw.get("review").and_then(|each| {
        Some(ReviewFacts {
            at: number(each, "at")?,
            findings: small(each, "findings")?,
            fixed: small(each, "fixed"),
        })
    });

    LocalFacts {
        checks,
        review,
        marked_at: number(&raw, "markedAt"),
    }
}

const fn status_of(status: Option<&PrStatus>) -> BarStatus {
    match status {
        Some(PrStatus::Merged) => BarStatus::Merged,
        Some(PrStatus::Mergeable) => BarStatus::Mergeable,
        Some(PrStatus::Failing) => BarStatus::Failing,
        Some(PrStatus::Conflict) => BarStatus::Conflict,
        Some(PrStatus::Pending) => BarStatus::Pending,
        Some(PrStatus::Blocked) => BarStatus::Blocked,
        Some(PrStatus::Closed) => BarStatus::Closed,
        Some(PrStatus::Unknown | PrStatus::Unrecognized(_)) | None => BarStatus::Unknown,
    }
}

fn decision_of(text: &str) -> Option<Decision> {
    match text {
        "APPROVED" => Some(Decision::Approved),
        "CHANGES_REQUESTED" => Some(Decision::ChangesRequested),
        "REVIEW_REQUIRED" => Some(Decision::ReviewRequired),
        "" => Some(Decision::None),
        _ => None,
    }
}

fn reviewer_state(text: &str) -> Option<ReviewerState> {
    match text {
        "reviewing" => Some(ReviewerState::Reviewing),
        "reviewed" => Some(ReviewerState::Reviewed),
        "changes" => Some(ReviewerState::Changes),
        "comments" => Some(ReviewerState::Comments),
        "limited" => Some(ReviewerState::Limited),
        "skipped" => Some(ReviewerState::Skipped),
        "failed" => Some(ReviewerState::Failed),
        "none" => Some(ReviewerState::None),
        _ => None,
    }
}

fn reviewer_name(text: &str) -> Option<ReviewerName> {
    match text {
        "Copilot" => Some(ReviewerName::Copilot),
        "CodeRabbit" => Some(ReviewerName::CodeRabbit),
        _ => None,
    }
}

/// One link as the bar reads its PR (`prFactsOf`): a link with none, or a PR of a stack the workspace does not claim, is not one.
/// A reviewer the bar does not know is left out.
fn pr_of(link: &TopLink) -> Option<ProgressPr> {
    let pr = link
        .pr
        .as_ref()
        .filter(|each| each.claimed != Some(false))?;

    Some(ProgressPr {
        status: status_of(link.status.as_ref()),
        draft: pr.draft,
        reviewers: pr
            .reviewers
            .iter()
            .flatten()
            .filter_map(|each| {
                Some(Reviewer {
                    name: reviewer_name(&each.name)?,
                    state: reviewer_state(&each.state)?,
                })
            })
            .collect(),
        layer: pr.layer.map(|layer| Layer {
            index: layer.number,
            of: layer.of,
        }),
        decision: pr.decision.as_deref().and_then(decision_of),
        human_threads: pr
            .human_threads
            .map(|count| u32::try_from(count).unwrap_or(u32::MAX)),
        behind: pr.behind,
        head: pr.head.clone(),
        ci_failed_head: pr.ci_failed_head.clone(),
        checks_pending: pr.checks_pending,
        has_checks: pr.has_checks,
        ci_at: pr.ci_at,
    })
}

/// The name `serde` gives a bar enum on the wire.
fn name_of<Named: Serialize>(named: &Named) -> String {
    serde_json::to_value(named)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn model(progress: &Progress) -> StateProgress {
    StateProgress {
        cells: progress.cells.iter().map(name_of).collect(),
        current: name_of(&progress.current),
        mergeable: progress.mergeable,
        closed: progress.closed,
        text: progress.text.clone(),
        bar: bar(progress)
            .into_iter()
            .map(|cell| StateBarCell {
                glyph: cell.glyph,
                color: cell.color,
            })
            .collect(),
    }
}

/// The progress of workspace `ws`: the least advanced of its claimed PRs, else the work before a PR; a merged cache is fully
/// done. `busy` is the agent working, which turns a failed current cell into a running one.
#[must_use]
pub(crate) fn of(meta: &Path, ws: &str, busy: bool) -> StateProgress {
    let cache = caches::top(meta, ws).cache;
    let merged = !cache.merged.is_empty();
    let base = ProgressFacts {
        phase: phase_record(meta, ws),
        local: local_facts(meta, ws),
        pr: None,
        merged: false,
        busy,
    };
    let prs: Vec<ProgressPr> = cache.links.iter().filter_map(pr_of).collect();

    if merged || prs.is_empty() {
        return model(&progress_of(&ProgressFacts { merged, ..base }));
    }

    let each: Vec<Progress> = prs
        .into_iter()
        .map(|pr| {
            if pr.status == BarStatus::Merged {
                progress_of(&ProgressFacts {
                    merged: true,
                    ..base.clone()
                })
            } else {
                progress_of(&ProgressFacts {
                    pr: Some(pr),
                    ..base.clone()
                })
            }
        })
        .collect();

    model(
        &least_advanced(&each)
            .cloned()
            .unwrap_or_else(|| progress_of(&base)),
    )
}
