//! A workspace progress bar.
//!
//! Missing or misshapen files say nothing, field by field, so the bar draws from the rest.

use std::fs;
use std::path::Path;

use ob_prlist::Bots;
use ob_proto::gui::{PrStatus, StateBarCell, StateProgress, TopLink};
use ob_state::{
    CheckOutcome, Decision, Layer, LocalFacts, LocalPhase, PhaseRecord, PrStatus as BarStatus,
    ProblemPr, Progress, ProgressFacts, ProgressPr, ReviewFacts, Reviewer, ReviewerState,
    StepFacts, StepNotes, bar, least_advanced, problem_count, progress_of, steps_of,
};
use serde::Serialize;
use serde_json::Value;

use crate::sidebar::CheckIn;
use crate::{caches, steps};

/// Version of `<meta>/progress/<ws>.json` whose checks are read.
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

/// None when missing, unknown phase or layer out of range.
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

/// Another version drops its checks, whose keys cannot be read.
fn local_facts(meta: &Path, ws: &str) -> LocalFacts {
    let Some(raw) = read_json(&meta.join("progress").join(format!("{ws}.json"))) else {
        return LocalFacts::default();
    };
    let current = number(&raw, "v") == Some(LOCAL_FACTS_VERSION);
    let section = |name: &str| {
        raw.get(name)
            .and_then(Value::as_object)
            .filter(|_| current)
            .into_iter()
            .flatten()
    };
    let checks = section("checks")
        .filter_map(|(key, value)| Some((key.clone(), outcome(value)?)))
        .collect();
    let refused = section("refused")
        .filter_map(|(key, value)| Some((key.clone(), value.as_u64()?)))
        .collect();
    let review = raw.get("review").and_then(|each| {
        Some(ReviewFacts {
            at: number(each, "at")?,
            findings: small(each, "findings")?,
            fixed: small(each, "fixed"),
            skipped: small(each, "skipped"),
        })
    });

    LocalFacts {
        checks,
        refused,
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
        Some(PrStatus::Unknown) | None => BarStatus::Unknown,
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

/// None without a PR or for a stack the workspace does not claim; unknown reviewers are left out.
fn pr_of(bots: Bots, link: &TopLink) -> Option<ProgressPr> {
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
                let bot = bots.named(&each.name)?;
                Some(Reviewer {
                    name: bot.name.to_owned(),
                    state: reviewer_state(&each.state)?,
                    advisory: bot.advisory,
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

/// `rows` is your PR list, the one place bot threads are counted.
fn problem_of(bots: Bots, link: &TopLink, rows: &[CheckIn]) -> Option<ProblemPr> {
    let top = link.pr.as_ref()?;
    let row = rows
        .iter()
        .find(|row| row.repo == top.repo && row.number == top.number);
    let failing = top.checks.as_ref().map_or(0, |checks| checks.failing.len());

    Some(ProblemPr {
        repo: top.repo.clone(),
        conflicting: top.conflicting == Some(true),
        pr: pr_of(bots, link)?,
        failing: u32::try_from(failing).unwrap_or(u32::MAX),
        bot_threads: row
            .and_then(|row| row.bot_threads)
            .map_or(0, |count| u32::try_from(count).unwrap_or(u32::MAX)),
    })
}

/// Wire name.
fn name_of<Named: Serialize>(named: &Named) -> String {
    serde_json::to_value(named)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn model(progress: &Progress, facts: &StepFacts) -> StateProgress {
    StateProgress {
        steps: Some(steps::wire(&steps_of(progress, facts), &facts.notes)),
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

/// The least advanced claimed PR, else pre-PR work; a merged cache is done. `busy` turns a failed current cell into a
/// running one.
#[must_use]
pub(crate) fn of(
    (bots, meta): (Bots, &Path),
    ws: &str,
    held: Option<&Value>,
    busy: bool,
    facts: &StepFacts,
) -> StateProgress {
    let cache = caches::top(held, ws).cache;
    let merged = !cache.merged.is_empty();
    let local = local_facts(meta, ws);
    let facts = &StepFacts {
        notes: StepNotes::of(&local),
        ..facts.clone()
    };
    let base = ProgressFacts {
        phase: phase_record(meta, ws),
        local,
        pr: None,
        merged: false,
        busy,
    };
    let prs: Vec<ProgressPr> = cache
        .links
        .iter()
        .filter_map(|link| pr_of(bots, link))
        .collect();

    if merged || prs.is_empty() {
        return model(&progress_of(&ProgressFacts { merged, ..base }), facts);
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
        facts,
    )
}

/// The count of problems over every claimed PR, else over pre-PR work.
#[must_use]
pub(crate) fn problems(
    bots: Bots,
    meta: &Path,
    ws: &str,
    held: Option<&Value>,
    rows: &[CheckIn],
) -> u32 {
    let cache = caches::top(held, ws).cache;
    let base = ProgressFacts {
        phase: phase_record(meta, ws),
        local: local_facts(meta, ws),
        pr: None,
        merged: !cache.merged.is_empty(),
        busy: false,
    };
    let prs: Vec<ProblemPr> = cache
        .links
        .iter()
        .filter_map(|link| problem_of(bots, link, rows))
        .collect();

    problem_count(&base, &prs)
}
