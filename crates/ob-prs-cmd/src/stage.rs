//! The list sections, Next column and keys all read this.

use ob_termtext::Color;

use crate::row::PrRow;

/// Declared in list order: what needs me first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Conflict,
    Failing,
    Changes,
    Behind,
    Draft,
    Running,
    Review,
    Ready,
    Queued,
    Merged,
}

pub const STAGES: [Stage; 10] = [
    Stage::Conflict,
    Stage::Failing,
    Stage::Changes,
    Stage::Behind,
    Stage::Draft,
    Stage::Running,
    Stage::Review,
    Stage::Ready,
    Stage::Queued,
    Stage::Merged,
];

#[derive(Debug, Clone, Copy)]
pub struct StageLook {
    pub icon: &'static str,
    /// Second pulse glyph, same width as `icon`.
    pub alt: Option<&'static str>,
    pub color: Color,
    pub title: &'static str,
}

impl Stage {
    /// As the cache and the goldens spell it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Conflict => "conflict",
            Self::Failing => "failing",
            Self::Changes => "changes",
            Self::Behind => "behind",
            Self::Draft => "draft",
            Self::Running => "running",
            Self::Review => "review",
            Self::Ready => "ready",
            Self::Queued => "queued",
            Self::Merged => "merged",
        }
    }

    #[must_use]
    pub const fn look(self) -> StageLook {
        let (icon, alt, color, title) = match self {
            Self::Conflict => ("\u{f0241}", Some("\u{f0238}"), Color::Red, "Conflicting"),
            Self::Failing => ("\u{f0159}", None, Color::Red, "Checks failing"),
            Self::Changes => ("\u{f0028}", None, Color::Red, "Changes requested"),
            Self::Behind => ("\u{f14ce}", None, Color::Yellow, "Behind base"),
            Self::Draft => ("\u{f0766}", None, Color::Grey, "Draft"),
            Self::Running => ("\u{f0996}", None, Color::Yellow, "Checks running"),
            Self::Review => ("\u{f0208}", None, Color::Yellow, "Needs review"),
            Self::Ready => ("\u{f05e0}", None, Color::Green, "Ready to merge"),
            Self::Queued => ("\u{f052b}", None, Color::Blue, "Merge queue"),
            Self::Merged => ("\u{f062d}", None, Color::Purple, "Merged"),
        };

        StageLook {
            icon,
            alt,
            color,
            title,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrAction {
    Merge,
    Ready,
    Update,
    Rerun,
    Auto,
    NoAuto,
}

impl PrAction {
    /// Pane-only key and legend word.
    #[must_use]
    pub const fn key(self) -> (&'static str, &'static str) {
        match self {
            Self::Merge => ("m", "merge"),
            Self::Ready => ("y", "ready"),
            Self::Update => ("u", "update branch"),
            Self::Rerun => ("R", "rerun failed"),
            Self::Auto => ("A", "auto-merge"),
            Self::NoAuto => ("A", "stop auto-merge"),
        }
    }

    /// As the goldens spell it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Ready => "ready",
            Self::Update => "update",
            Self::Rerun => "rerun",
            Self::Auto => "auto",
            Self::NoAuto => "no-auto",
        }
    }
}

/// First match wins. Merged and queued override everything; auto-merge does not, since it cannot finish while red, conflicting or blocked.
#[must_use]
pub fn stage_of(pr: &PrRow) -> Stage {
    let decision = pr.decision.as_deref();
    let state = pr.merge_state.as_deref();

    if PrRow::flag(pr.merged) {
        Stage::Merged
    } else if PrRow::flag(pr.queued) {
        Stage::Queued
    } else if pr.conflicted() {
        Stage::Conflict
    } else if pr.ci.as_deref() == Some("failure") {
        Stage::Failing
    } else if decision == Some("CHANGES_REQUESTED") || pr.human_threads.unwrap_or(0) > 0 {
        Stage::Changes
    } else if state == Some("BEHIND") {
        Stage::Behind
    } else if pr.draft {
        Stage::Draft
    } else if pr.ci.as_deref() == Some("pending") {
        Stage::Running
    } else if decision == Some("REVIEW_REQUIRED")
        || state == Some("BLOCKED")
        || PrRow::flag(pr.gated)
    {
        Stage::Review
    } else {
        Stage::Ready
    }
}

fn blocked_label(decision: Option<&str>) -> &'static str {
    match decision {
        Some("CHANGES_REQUESTED") => "changes",
        Some("REVIEW_REQUIRED") => "review",
        _ => "blocked",
    }
}

fn clean_label(ci: Option<&str>) -> &'static str {
    match ci {
        Some("failure") => "yes CI✗",
        Some("pending") => "yes CI…",
        _ => "yes",
    }
}

/// The state-only reason a PR cannot merge; none when GitHub's merge state is clean.
fn unmergeable(pr: &PrRow) -> Option<&'static str> {
    let state = pr.merge_state.as_deref();

    if PrRow::flag(pr.merged) {
        Some("merged")
    } else if PrRow::flag(pr.queued) {
        Some("queued")
    } else if pr.conflicted() {
        Some("conflict")
    } else if pr.draft || state == Some("DRAFT") {
        Some("draft")
    } else if state == Some("BEHIND") {
        Some("behind")
    } else if state == Some("BLOCKED") {
        Some(blocked_label(pr.decision.as_deref()))
    } else {
        None
    }
}

/// Whether GitHub offers its merge button, and one word for why not.
///
/// Red checks do not count against it, only states that block the button.
#[must_use]
pub fn mergeability(pr: &PrRow) -> (bool, String) {
    if let Some(why) = unmergeable(pr) {
        return (false, why.to_owned());
    }

    if matches!(
        pr.merge_state.as_deref(),
        Some("CLEAN" | "UNSTABLE" | "HAS_HOOKS")
    ) {
        return (true, clean_label(pr.ci.as_deref()).to_owned());
    }

    (false, "?".to_owned())
}

#[must_use]
pub fn actions_of(pr: &PrRow) -> Vec<PrAction> {
    let stage = stage_of(pr);
    let mut out = Vec::new();

    if stage == Stage::Ready {
        out.push(PrAction::Merge);
    }

    if stage == Stage::Behind {
        out.push(PrAction::Update);
    }

    if stage == Stage::Failing {
        out.push(PrAction::Rerun);
    }

    if pr.draft && !PrRow::flag(pr.merged) {
        out.push(PrAction::Ready);
    }

    if PrRow::flag(pr.auto_merge) {
        out.push(PrAction::NoAuto);
    } else if matches!(stage, Stage::Running | Stage::Review | Stage::Ready) {
        out.push(PrAction::Auto);
    }

    out
}

fn changes_text(pr: &PrRow) -> String {
    if pr.decision.as_deref() == Some("CHANGES_REQUESTED") {
        return "address review".to_owned();
    }

    let threads = pr.human_threads.unwrap_or(0);

    format!(
        "reply to {threads} thread{}",
        if threads == 1 { "" } else { "s" }
    )
}

/// The bool is true when the step is mine, not waiting on CI or a reviewer.
fn next_step(pr: &PrRow) -> (String, bool) {
    let auto = PrRow::flag(pr.auto_merge) && !PrRow::flag(pr.queued) && !PrRow::flag(pr.merged);
    let step = |text: &str, mine: bool| {
        (
            if auto {
                format!("{text}+auto")
            } else {
                text.to_owned()
            },
            mine,
        )
    };
    let ci = pr.ci.as_deref();

    match stage_of(pr) {
        Stage::Merged => step("done", false),
        Stage::Queued => step("in merge queue", false),
        Stage::Conflict => step("fix conflicts", true),
        Stage::Failing => step("rerun or fix CI", true),
        Stage::Changes => step(&changes_text(pr), true),
        Stage::Behind => step("update branch", true),
        Stage::Draft if ci == Some("pending") => step("wait: CI", false),
        Stage::Draft => step("mark ready", true),
        Stage::Running => step("wait: CI", false),
        Stage::Review if pr.decision.as_deref() != Some("REVIEW_REQUIRED") => {
            step("blocked by rules", true)
        }
        Stage::Review if PrRow::flag(pr.review_requested) => step("wait: reviewer", false),
        Stage::Review => step("request review", true),
        Stage::Ready => step("merge", true),
    }
}

#[must_use]
pub fn next_of(pr: &PrRow) -> String {
    next_step(pr).0
}

#[must_use]
pub fn needs_me(pr: &PrRow) -> bool {
    next_step(pr).1
}

/// Keeps row order within a group; empty stages are left out.
#[must_use]
pub fn sections_of(rows: &[PrRow]) -> Vec<(Stage, Vec<PrRow>)> {
    STAGES
        .iter()
        .filter_map(|stage| {
            let found: Vec<PrRow> = rows
                .iter()
                .filter(|row| stage_of(row) == *stage)
                .cloned()
                .collect();

            (!found.is_empty()).then_some((*stage, found))
        })
        .collect()
}
