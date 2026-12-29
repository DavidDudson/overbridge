//! The progress bar of a workspace: where it is in its lifecycle, as a row of sixteen cells.
//!
//! Each gate (a check, a review, CI) is followed by the fixes it asked for. The caller supplies the
//! facts; [`progress_of`] turns them into cells, the current stage and a line of text; [`bar`]
//! draws the cells.

use std::collections::{BTreeMap, BTreeSet};

use serde::de::value::{Error, StrDeserializer};
use serde::{Deserialize, Serialize};

const STAGE_COUNT: usize = 16;

/// One step of the lifecycle, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    Plan,
    Implement,
    Check,
    CheckFix,
    #[serde(rename = "mob-review")]
    Review,
    ReviewFix,
    Pr,
    Ci,
    CiFix,
    AiReview,
    AiFix,
    HumanReview,
    HumanFix,
    SyncMain,
    Mergeable,
    Merged,
}

/// The four runs of stages the bar groups with a separator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StageGroup {
    Local,
    Remote,
    People,
    Land,
}

impl Stage {
    /// Every stage, in lifecycle order.
    pub const ALL: [Self; STAGE_COUNT] = [
        Self::Plan,
        Self::Implement,
        Self::Check,
        Self::CheckFix,
        Self::Review,
        Self::ReviewFix,
        Self::Pr,
        Self::Ci,
        Self::CiFix,
        Self::AiReview,
        Self::AiFix,
        Self::HumanReview,
        Self::HumanFix,
        Self::SyncMain,
        Self::Mergeable,
        Self::Merged,
    ];

    pub(crate) const fn index(self) -> usize {
        match self {
            Self::Plan => 0,
            Self::Implement => 1,
            Self::Check => 2,
            Self::CheckFix => 3,
            Self::Review => 4,
            Self::ReviewFix => 5,
            Self::Pr => 6,
            Self::Ci => 7,
            Self::CiFix => 8,
            Self::AiReview => 9,
            Self::AiFix => 10,
            Self::HumanReview => 11,
            Self::HumanFix => 12,
            Self::SyncMain => 13,
            Self::Mergeable => 14,
            Self::Merged => 15,
        }
    }

    /// The group the stage belongs to.
    #[must_use]
    pub const fn group(self) -> StageGroup {
        match self {
            Self::Plan
            | Self::Implement
            | Self::Check
            | Self::CheckFix
            | Self::Review
            | Self::ReviewFix => StageGroup::Local,
            Self::Pr | Self::Ci | Self::CiFix => StageGroup::Remote,
            Self::AiReview | Self::AiFix | Self::HumanReview | Self::HumanFix => StageGroup::People,
            Self::SyncMain | Self::Mergeable | Self::Merged => StageGroup::Land,
        }
    }

    /// The words the card uses for the stage.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Implement => "implement",
            Self::Check => "local check",
            Self::CheckFix => "check fixes",
            Self::Review => "mob review",
            Self::ReviewFix => "review fixes",
            Self::Pr => "PR",
            Self::Ci => "CI",
            Self::CiFix => "CI fixes",
            Self::AiReview => "AI review",
            Self::AiFix => "AI fixes",
            Self::HumanReview => "human review",
            Self::HumanFix => "human fixes",
            Self::SyncMain => "sync main",
            Self::Mergeable => "mergeable",
            Self::Merged => "merged",
        }
    }

    /// The section and step the status line names: `check:fix`, `ai:review`. A fix cell shares its gate's section.
    #[must_use]
    pub const fn section_step(self) -> (&'static str, &'static str) {
        match self {
            Self::Plan => ("plan", "design"),
            Self::Implement => ("implement", "code"),
            Self::Check => ("check", "run"),
            Self::CheckFix => ("check", "fix"),
            Self::Review => ("review", "panel"),
            Self::ReviewFix => ("review", "fix"),
            Self::Pr => ("pr", "open"),
            Self::Ci => ("ci", "run"),
            Self::CiFix => ("ci", "fix"),
            Self::AiReview => ("ai", "review"),
            Self::AiFix => ("ai", "fix"),
            Self::HumanReview => ("human", "review"),
            Self::HumanFix => ("human", "fix"),
            Self::SyncMain => ("land", "sync"),
            Self::Mergeable => ("land", "ready"),
            Self::Merged => ("land", "merged"),
        }
    }

    /// The stage whose segment this one is drawn in.
    const fn segment(self) -> Self {
        match self {
            Self::CheckFix => Self::Check,
            Self::ReviewFix => Self::Review,
            Self::CiFix => Self::Ci,
            Self::AiFix => Self::AiReview,
            Self::HumanFix => Self::HumanReview,
            Self::Plan
            | Self::Implement
            | Self::Check
            | Self::Review
            | Self::Pr
            | Self::Ci
            | Self::AiReview
            | Self::HumanReview
            | Self::SyncMain
            | Self::Mergeable
            | Self::Merged => self,
        }
    }
}

/// One cell's state. `Clean` is a fix cell whose gate found nothing; `Skipped` is a cell passed over on the way to a later one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Cell {
    Pending,
    Running,
    Failed,
    Done,
    Clean,
    Skipped,
    #[serde(rename = "n/a")]
    NotApplicable,
}

impl Cell {
    const fn is_settled(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Clean | Self::Skipped | Self::NotApplicable
        )
    }

    const fn is_reached(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Clean | Self::Running | Self::Failed
        )
    }
}

/// One segment of the graphical bar, which draws each gate and the fixes it asked for as one. Later variants win the fold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Segment {
    NotReached,
    Done,
    Running,
    Failed,
    Merged,
}

const fn segment_of(cell: Cell) -> Segment {
    match cell {
        Cell::Done | Cell::Clean => Segment::Done,
        Cell::Running => Segment::Running,
        Cell::Failed => Segment::Failed,
        Cell::Pending | Cell::Skipped | Cell::NotApplicable => Segment::NotReached,
    }
}

/// The graphical bar's eleven segments from a card's cell names, one per [`Stage::ALL`] entry. A name this build does
/// not know reads as pending, and a merged PR fills every segment.
#[must_use]
pub fn segments(names: &[String]) -> Vec<(StageGroup, Segment)> {
    let cell = |stage: Stage| {
        names
            .get(stage.index())
            .and_then(|name| Cell::deserialize(StrDeserializer::<Error>::new(name)).ok())
            .unwrap_or(Cell::Pending)
    };
    let merged = cell(Stage::Merged) == Cell::Done;

    Stage::ALL
        .into_iter()
        .filter(|stage| stage.segment() == *stage)
        .map(|gate| {
            let folded = Stage::ALL
                .into_iter()
                .filter(|stage| stage.segment() == gate)
                .map(|stage| segment_of(cell(stage)))
                .fold(Segment::NotReached, Ord::max);
            let segment = if merged { Segment::Merged } else { folded };
            (gate.group(), segment)
        })
        .collect()
}

/// The local phase the agent reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LocalPhase {
    Plan,
    Implement,
    MobReview,
}

/// Layer `n` of a stack of `of` layers, 1-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer {
    #[serde(rename = "n")]
    pub index: u32,
    pub of: u32,
}

/// The phase record: the phase, the stack layer being built, and when it began (epoch ms).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhaseRecord {
    pub phase: LocalPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<Layer>,
    pub at: u64,
}

/// The last outcome of one check command group: when it last passed and when it last failed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckOutcome {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_at: Option<u64>,
}

/// The last mob-review panel: when it ran, how many findings, and how many were fixed or skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewFacts {
    pub at: u64,
    pub findings: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<u32>,
}

/// What the workspace's own tools recorded. Check keys are the repo and the command split by a tab.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LocalFacts {
    pub checks: BTreeMap<String, CheckOutcome>,
    /// When each command was last refused as too broad, keyed as `checks`. It never ran, so it is no check.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub refused: BTreeMap<String, u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewFacts>,
    /// When the review's fixes were marked done.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marked_at: Option<u64>,
}

/// A PR's overall status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PrStatus {
    Merged,
    Mergeable,
    Failing,
    Conflict,
    Pending,
    Blocked,
    Closed,
    Unknown,
}

/// GitHub's review decision; `None` is the empty string, a PR that needs no review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decision {
    #[serde(rename = "APPROVED")]
    Approved,
    #[serde(rename = "CHANGES_REQUESTED")]
    ChangesRequested,
    #[serde(rename = "REVIEW_REQUIRED")]
    ReviewRequired,
    #[serde(rename = "")]
    None,
}

/// The AI reviewers the bar knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewerName {
    Copilot,
    CodeRabbit,
}

/// Where an AI reviewer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewerState {
    Reviewing,
    Reviewed,
    Changes,
    Comments,
    Limited,
    Skipped,
    Failed,
    None,
}

/// One AI reviewer on a PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reviewer {
    pub name: ReviewerName,
    pub state: ReviewerState,
}

/// One claimed PR, as the bar reads it. An unset option means the fact was not read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressPr {
    pub status: PrStatus,
    pub draft: bool,
    #[serde(default)]
    pub reviewers: Vec<Reviewer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<Layer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human_threads: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The head commit CI last failed on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_failed_head: Option<String>,
    /// Some check is still running; unset on an older cache, where a pending status stands in for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks_pending: Option<bool>,
    /// False when the PR has no checks at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_checks: Option<bool>,
    /// When the PR's last check finished, epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_at: Option<u64>,
}

/// Everything the bar reads for one PR (or the work before one).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProgressFacts {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<PhaseRecord>,
    pub local: LocalFacts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<ProgressPr>,
    pub merged: bool,
    /// The agent is working, so a failed current cell is being fixed.
    pub busy: bool,
}

/// The progress of one PR's work: a cell per stage in order, the current stage and the one line of text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// One cell per [`Stage::ALL`] entry, in order.
    pub cells: Vec<Cell>,
    pub current: Stage,
    /// Every cell up to mergeable is settled: the bar turns cyan.
    pub mergeable: bool,
    /// The PR was closed without merging.
    pub closed: bool,
    /// The stage and one detail: `check fixes · lint`, `implement (stack 2/3)`.
    pub text: String,
}

impl Progress {
    /// The cell of one stage.
    #[must_use]
    pub fn cell(&self, stage: Stage) -> Cell {
        self.cells
            .get(stage.index())
            .copied()
            .unwrap_or(Cell::Pending)
    }
}

/// One drawn cell of the bar: its glyph and colour name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BarCell {
    pub glyph: String,
    pub color: String,
}

#[derive(Clone, Copy)]
struct Grid([Cell; STAGE_COUNT]);

impl Grid {
    const fn new(cell: Cell) -> Self {
        Self([cell; STAGE_COUNT])
    }

    fn get(&self, stage: Stage) -> Cell {
        self.0.get(stage.index()).copied().unwrap_or(Cell::Pending)
    }

    fn set(&mut self, stage: Stage, cell: Cell) {
        if let Some(slot) = self.0.get_mut(stage.index()) {
            *slot = cell;
        }
    }
}

/// The repo and check family of a key, which is the repo and the command split by a tab.
fn covering_key(key: &str) -> (&str, String) {
    let (repo, command) = key.split_once('\t').unwrap_or(("", key));
    (repo, check_family(command))
}

/// The last pass of each repo and family.
fn latest_passes(local: &LocalFacts) -> BTreeMap<(&str, String), u64> {
    local
        .checks
        .iter()
        .filter_map(|(key, outcome)| Some((covering_key(key), outcome.ok_at?)))
        .fold(BTreeMap::new(), |mut latest, (family, at)| {
            let slot = latest.entry(family).or_insert(at);
            *slot = at.max(*slot);
            latest
        })
}

/// Group keys whose last failure no pass of the same repo and family has followed, sorted.
pub(crate) fn failing_groups(local: &LocalFacts) -> Vec<&str> {
    let passed = latest_passes(local);
    local
        .checks
        .iter()
        .filter(|(key, outcome)| {
            outcome
                .fail_at
                .is_some_and(|fail| passed.get(&covering_key(key)).is_none_or(|ok| fail > *ok))
        })
        .map(|(key, _)| key.as_str())
        .collect()
}

const fn active(running: bool) -> Cell {
    if running {
        Cell::Running
    } else {
        Cell::Pending
    }
}

const fn stage_cell(done: bool, otherwise: Cell) -> Cell {
    if done { Cell::Done } else { otherwise }
}

/// Whether the mob-review result stands for the current work: one from before the phase began (a stale pass) does not.
fn review_is_current(facts: &ProgressFacts) -> bool {
    let phase = facts.phase.map(|record| record.phase);
    facts.local.review.is_some_and(|review| {
        phase != Some(LocalPhase::MobReview)
            || facts.phase.is_none_or(|record| review.at >= record.at)
    })
}

fn check_fix_cell(local: &LocalFacts) -> Cell {
    let had_fail = local
        .checks
        .values()
        .any(|outcome| outcome.fail_at.is_some());
    if local.checks.is_empty() {
        Cell::Pending
    } else if !failing_groups(local).is_empty() {
        Cell::Failed
    } else if had_fail {
        Cell::Done
    } else {
        Cell::Clean
    }
}

fn review_fix_cell(local: &LocalFacts, review_current: bool) -> Cell {
    let Some(review) = local.review.filter(|_| review_current) else {
        return Cell::Pending;
    };
    if review.findings == 0 {
        Cell::Clean
    } else if local.marked_at.is_some_and(|marked| marked >= review.at)
        || review
            .fixed
            .unwrap_or(0)
            .saturating_add(review.skipped.unwrap_or(0))
            >= review.findings
    {
        Cell::Done
    } else {
        Cell::Failed
    }
}

fn local_cells(facts: &ProgressFacts, pr_exists: bool, grid: &mut Grid) {
    let phase = facts.phase.map(|record| record.phase);
    let checked = !facts.local.checks.is_empty();
    let reviewed = facts.local.review.is_some();
    let review_current = review_is_current(facts);
    let in_review = phase == Some(LocalPhase::MobReview);
    let past_plan =
        phase == Some(LocalPhase::Implement) || in_review || checked || reviewed || pr_exists;
    let past_implement =
        in_review || reviewed || pr_exists || (checked && phase != Some(LocalPhase::Implement));

    grid.set(
        Stage::Plan,
        stage_cell(past_plan, active(phase == Some(LocalPhase::Plan))),
    );
    grid.set(
        Stage::Implement,
        stage_cell(past_implement, active(phase == Some(LocalPhase::Implement))),
    );
    grid.set(
        Stage::Check,
        if checked { Cell::Done } else { Cell::Pending },
    );
    grid.set(Stage::CheckFix, check_fix_cell(&facts.local));
    grid.set(
        Stage::Review,
        stage_cell(review_current, active(in_review && !pr_exists)),
    );
    grid.set(
        Stage::ReviewFix,
        review_fix_cell(&facts.local, review_current),
    );
}

/// Failed while CI fails; once a later head is green, done; green with no failure seen, clean.
fn ci_fix_cell(pr: &ProgressPr, ci: Cell) -> Cell {
    if pr.status == PrStatus::Failing {
        Cell::Failed
    } else if ci != Cell::Done {
        if pr.ci_failed_head.is_some() && pr.ci_failed_head != pr.head {
            Cell::Running
        } else {
            Cell::Pending
        }
    } else if pr.ci_failed_head.is_some() {
        Cell::Done
    } else {
        Cell::Clean
    }
}

/// The human review cells from the decision and human threads; a cache without the decision falls back to whether the PR is mergeable.
fn human_cells(pr: &ProgressPr) -> (Cell, Cell) {
    let threads = pr.human_threads.unwrap_or(0);
    let Some(decision) = pr.decision else {
        let approved = pr.status == PrStatus::Mergeable;
        let review = if approved { Cell::Done } else { Cell::Pending };
        let fix = if threads > 0 {
            Cell::Failed
        } else if approved {
            Cell::Clean
        } else {
            Cell::Pending
        };
        return (review, fix);
    };

    // a required review with open threads from people has been given: the threads are the work now
    let review = if decision == Decision::None {
        Cell::NotApplicable
    } else if decision == Decision::ReviewRequired && threads == 0 {
        Cell::Running
    } else {
        Cell::Done
    };
    let fix = if decision == Decision::ChangesRequested || threads > 0 {
        Cell::Failed
    } else if review == Cell::Done {
        Cell::Clean
    } else if review == Cell::NotApplicable {
        Cell::NotApplicable
    } else {
        Cell::Pending
    };

    (review, fix)
}

fn remote_cells(pr: Option<&ProgressPr>, merged: bool, grid: &mut Grid) {
    let (pr_cell, ci, ci_fix) = if merged {
        (Cell::Done, Cell::Done, Cell::Clean)
    } else if let Some(pr) = pr {
        // a conflicting PR runs no checks, so its CI is not known; a pending PR may only wait on a review or a sync
        // no checks after a failure means the new head's checks have not registered yet, not that the repo has none
        let no_checks = (pr.has_checks == Some(false)).then(|| {
            if pr.ci_failed_head.is_none() {
                Cell::NotApplicable
            } else {
                Cell::Pending
            }
        });
        let running = if pr.checks_pending.unwrap_or(pr.status == PrStatus::Pending) {
            Cell::Running
        } else {
            Cell::Done
        };
        let ci = if matches!(pr.status, PrStatus::Unknown | PrStatus::Conflict) {
            Cell::Pending
        } else {
            no_checks.unwrap_or(running)
        };
        let ci_fix = if ci == Cell::NotApplicable {
            Cell::NotApplicable
        } else {
            ci_fix_cell(pr, ci)
        };
        (
            if pr.draft { Cell::Running } else { Cell::Done },
            ci,
            ci_fix,
        )
    } else {
        (Cell::Pending, Cell::Pending, Cell::Pending)
    };

    grid.set(Stage::Pr, pr_cell);
    grid.set(Stage::Ci, ci);
    grid.set(Stage::CiFix, ci_fix);
}

const fn is_silent(state: ReviewerState) -> bool {
    matches!(
        state,
        ReviewerState::None
            | ReviewerState::Skipped
            | ReviewerState::Limited
            | ReviewerState::Failed
    )
}

fn people_cells(pr: Option<&ProgressPr>, merged: bool, grid: &mut Grid) {
    let (ai_review, ai_fix, human_review, human_fix) = if merged {
        (Cell::Done, Cell::Clean, Cell::Done, Cell::Clean)
    } else if let Some(pr) = pr {
        let active: Vec<&Reviewer> = pr
            .reviewers
            .iter()
            .filter(|reviewer| !is_silent(reviewer.state))
            .collect();
        // CodeRabbit is advisory: its running review is never a stage the PR waits in
        let ai_review = if active.is_empty() {
            Cell::NotApplicable
        } else if active.iter().any(|reviewer| {
            reviewer.state == ReviewerState::Reviewing && reviewer.name != ReviewerName::CodeRabbit
        }) {
            Cell::Running
        } else {
            Cell::Done
        };
        let feedback = active.iter().any(|reviewer| {
            matches!(
                reviewer.state,
                ReviewerState::Comments | ReviewerState::Changes
            )
        });
        let ai_fix = if feedback {
            Cell::Failed
        } else if ai_review == Cell::Done {
            Cell::Clean
        } else {
            ai_review
        };
        let (human_review, human_fix) = human_cells(pr);
        (ai_review, ai_fix, human_review, human_fix)
    } else {
        (Cell::Pending, Cell::Pending, Cell::Pending, Cell::Pending)
    };

    grid.set(Stage::AiReview, ai_review);
    grid.set(Stage::AiFix, ai_fix);
    grid.set(Stage::HumanReview, human_review);
    grid.set(Stage::HumanFix, human_fix);
}

fn land_cells(pr: Option<&ProgressPr>, merged: bool, grid: &mut Grid) {
    let (sync, mergeable, landed) = if merged {
        (Cell::Done, Cell::Done, Cell::Done)
    } else {
        let sync = match pr {
            Some(pr) if pr.status == PrStatus::Conflict || pr.behind == Some(true) => Cell::Failed,
            Some(pr) if pr.status != PrStatus::Unknown => Cell::Done,
            Some(_) | None => Cell::Pending,
        };
        let mergeable = if pr.is_some_and(|pr| pr.status == PrStatus::Mergeable) {
            Cell::Done
        } else {
            Cell::Pending
        };
        (sync, mergeable, Cell::Pending)
    };

    grid.set(Stage::SyncMain, sync);
    grid.set(Stage::Mergeable, mergeable);
    grid.set(Stage::Merged, landed);
}

fn raw_grid(facts: &ProgressFacts) -> Grid {
    let closed = facts
        .pr
        .as_ref()
        .is_some_and(|pr| pr.status == PrStatus::Closed);
    let pr = facts.pr.as_ref().filter(|_| !closed);
    let mut grid = Grid::new(Cell::Pending);

    // once merged, local findings left open no longer hold the work back
    if facts.merged {
        for stage in [
            Stage::Plan,
            Stage::Implement,
            Stage::Check,
            Stage::CheckFix,
            Stage::Review,
            Stage::ReviewFix,
        ] {
            grid.set(stage, Cell::Done);
        }
    } else {
        local_cells(facts, pr.is_some(), &mut grid);
    }
    remote_cells(pr, facts.merged, &mut grid);
    people_cells(pr, facts.merged, &mut grid);
    land_cells(pr, facts.merged, &mut grid);

    // green CI that finished after every local failure has run the checks again, so those failures no longer hold the card
    if let Some(pr) = pr
        && grid.get(Stage::CheckFix) == Cell::Failed
        && grid.get(Stage::Ci) == Cell::Done
        && pr.status != PrStatus::Failing
        && pr.ci_at.is_some_and(|ci_at| {
            failing_groups(&facts.local).into_iter().all(|key| {
                facts
                    .local
                    .checks
                    .get(key)
                    .and_then(|outcome| outcome.fail_at)
                    .unwrap_or(0)
                    < ci_at
            })
        })
    {
        grid.set(Stage::CheckFix, Cell::Done);
    }

    grid
}

/// Each cell from the facts alone, before cells passed over are marked skipped. One per stage, in order.
#[must_use]
pub fn raw_cells(facts: &ProgressFacts) -> Vec<Cell> {
    raw_grid(facts).0.to_vec()
}

/// A pending cell before the furthest one reached was passed over: the work moved on without it.
fn with_skips(cells: Grid) -> Grid {
    let furthest = cells.0.iter().rposition(|cell| cell.is_reached());
    let mut out = cells;
    for (idx, stage) in Stage::ALL.into_iter().enumerate() {
        if cells.get(stage) == Cell::Pending && furthest.is_some_and(|last| idx < last) {
            out.set(stage, Cell::Skipped);
        }
    }
    out
}

/// The first running or failed cell, else the first unsettled one, else merged.
fn current_of(cells: &Grid) -> Stage {
    Stage::ALL
        .into_iter()
        .find(|stage| matches!(cells.get(*stage), Cell::Running | Cell::Failed))
        .or_else(|| {
            Stage::ALL
                .into_iter()
                .find(|stage| !cells.get(*stage).is_settled())
        })
        .unwrap_or(Stage::Merged)
}

fn reviewer_names(facts: &ProgressFacts, states: &[ReviewerState]) -> String {
    facts.pr.as_ref().map_or_else(String::new, |pr| {
        pr.reviewers
            .iter()
            .filter(|reviewer| states.contains(&reviewer.state))
            .map(|reviewer| match reviewer.name {
                ReviewerName::Copilot => "Copilot",
                ReviewerName::CodeRabbit => "CodeRabbit",
            })
            .collect::<Vec<_>>()
            .join(", ")
    })
}

fn human_fix_detail(pr: Option<&ProgressPr>) -> String {
    let threads = pr.and_then(|pr| pr.human_threads).unwrap_or(0);
    let mut parts = Vec::new();
    if pr.is_some_and(|pr| pr.decision == Some(Decision::ChangesRequested)) {
        parts.push("changes requested".to_owned());
    }
    if threads > 0 {
        parts.push(format!("{threads} unresolved"));
    }
    parts.join(", ")
}

fn plural_findings(count: u32) -> String {
    format!("{count} finding{}", if count == 1 { "" } else { "s" })
}

fn when(cell: Cell, want: Cell, text: &str) -> String {
    if cell == want {
        text.to_owned()
    } else {
        String::new()
    }
}

/// How a recorded command stands, in the order the list takes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CheckResult {
    Failed,
    /// Refused as too broad, so nothing ran.
    Refused,
    Passed,
}

/// A recorded check command and how it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalCheck {
    pub command: String,
    pub result: CheckResult,
}

fn command_of(key: &str) -> &str {
    key.split_once('\t').map_or(key, |(_, rest)| rest)
}

/// Every recorded command, the failing ones first, then the refused. A command that fails in any repo is failed. A
/// failure or a refusal that a later pass covers is left out, since that command itself never passed.
pub(crate) fn recorded_checks(local: &LocalFacts) -> Vec<LocalCheck> {
    let failing: BTreeSet<&str> = failing_groups(local).into_iter().collect();
    let commands: BTreeMap<&str, bool> = local
        .checks
        .iter()
        .filter(|(key, outcome)| failing.contains(key.as_str()) || outcome.ok_at > outcome.fail_at)
        .fold(BTreeMap::new(), |mut commands, (key, _)| {
            let passed = commands.entry(command_of(key)).or_insert(true);
            *passed &= !failing.contains(key.as_str());
            commands
        });
    let passes = latest_passes(local);
    let refused: BTreeSet<&str> = local
        .refused
        .iter()
        .filter(|(key, at)| passes.get(&covering_key(key)).is_none_or(|ok| *at > ok))
        .map(|(key, _)| command_of(key))
        .collect();
    let ran = commands.into_iter().map(|(command, passed)| {
        let result = if passed {
            CheckResult::Passed
        } else {
            CheckResult::Failed
        };
        (command, result)
    });
    let mut checks: Vec<LocalCheck> = ran
        .chain(
            refused
                .into_iter()
                .map(|command| (command, CheckResult::Refused)),
        )
        .map(|(command, result)| LocalCheck {
            command: command.to_owned(),
            result,
        })
        .collect();
    checks.sort_by_key(|check| check.result);
    checks
}

pub(crate) fn check_fix_detail(local: &LocalFacts) -> String {
    let mut tools: Vec<String> = Vec::new();
    for key in failing_groups(local) {
        // a key is the repo and the command, split by a tab
        let command = key.split_once('\t').map_or(key, |(_, rest)| rest);
        let group = command_group(command);
        if !tools.contains(&group) {
            tools.push(group);
        }
    }
    tools.join(", ")
}

/// A stage's one detail; a stage with none gives an empty string.
fn detail_of(stage: Stage, cell: Cell, facts: &ProgressFacts) -> String {
    match stage {
        Stage::Implement => facts
            .phase
            .and_then(|record| record.layer)
            .map_or_else(String::new, |layer| format!("{}/{}", layer.index, layer.of)),
        Stage::CheckFix => check_fix_detail(&facts.local),
        Stage::ReviewFix => facts
            .local
            .review
            .map_or_else(String::new, |review| plural_findings(review.findings)),
        Stage::Pr => when(cell, Cell::Running, "draft"),
        Stage::Ci => when(cell, Cell::Running, "running"),
        Stage::AiReview => reviewer_names(facts, &[ReviewerState::Reviewing]),
        Stage::AiFix => reviewer_names(facts, &[ReviewerState::Comments, ReviewerState::Changes]),
        Stage::CiFix => when(cell, Cell::Failed, "failing"),
        Stage::HumanReview => when(cell, Cell::Running, "waiting"),
        Stage::HumanFix => human_fix_detail(facts.pr.as_ref()),
        Stage::SyncMain => match facts.pr.as_ref() {
            Some(pr) if pr.status == PrStatus::Conflict => "conflicts".to_owned(),
            Some(pr) if pr.behind == Some(true) => "behind main".to_owned(),
            Some(_) | None => String::new(),
        },
        Stage::Plan | Stage::Check | Stage::Review | Stage::Mergeable | Stage::Merged => {
            String::new()
        }
    }
}

/// The progress of one PR's work (or the work before a PR).
#[must_use]
pub fn progress_of(facts: &ProgressFacts) -> Progress {
    let raw = with_skips(raw_grid(facts));
    let current = current_of(&raw);
    let mut cells = raw;
    // a failed cell the agent is working on is being fixed
    if facts.busy && raw.get(current) == Cell::Failed {
        cells.set(current, Cell::Running);
    }
    let mergeable = cells.get(Stage::Mergeable) == Cell::Done
        && cells.get(Stage::Merged) != Cell::Done
        && Stage::ALL
            .into_iter()
            .take(Stage::Mergeable.index())
            .all(|stage| raw.get(stage).is_settled());
    let closed = facts
        .pr
        .as_ref()
        .is_some_and(|pr| pr.status == PrStatus::Closed);
    let label = if mergeable {
        Stage::Mergeable.label()
    } else {
        current.label()
    };
    let detail = if mergeable {
        String::new()
    } else {
        detail_of(current, raw.get(current), facts)
    };
    let text = if closed {
        "closed PR".to_owned()
    } else {
        let detail = if detail.is_empty() {
            String::new()
        } else {
            format!(" · {detail}")
        };
        let layer = facts
            .pr
            .as_ref()
            .and_then(|pr| pr.layer)
            .map_or_else(String::new, |layer| {
                format!(" (stack {}/{})", layer.index, layer.of)
            });
        format!("{label}{detail}{layer}")
    };

    Progress {
        cells: cells.0.to_vec(),
        current,
        mergeable,
        closed,
        text,
    }
}

const fn rank_of(progress: &Progress) -> usize {
    (if progress.mergeable {
        Stage::Mergeable
    } else {
        progress.current
    })
    .index()
}

/// The least advanced of several PRs' progress, so the card shows what is furthest behind.
///
/// A closed PR sorts last: open work matters more. A mergeable PR ranks at mergeable, before a merged one. Ties keep the first.
#[must_use]
pub fn least_advanced(list: &[Progress]) -> Option<&Progress> {
    list.iter()
        .min_by_key(|progress| (progress.closed, rank_of(progress)))
}

const fn look_of(cell: Cell) -> (&'static str, &'static str) {
    match cell {
        Cell::Done => ("■", "green"),
        Cell::Clean => ("▪", "green"),
        Cell::Running => ("■", "yellow"),
        Cell::Failed => ("■", "red"),
        Cell::Pending => ("□", "grey"),
        Cell::Skipped | Cell::NotApplicable => ("▪", "grey"),
    }
}

fn bar_cell(glyph: &str, color: &str) -> BarCell {
    BarCell {
        glyph: glyph.to_owned(),
        color: color.to_owned(),
    }
}

/// The bar as cells, with a separator between groups. A mergeable bar is cyan and a merged one purple, like a merged PR; a
/// failed cell stays red.
#[must_use]
pub fn bar(progress: &Progress) -> Vec<BarCell> {
    let tone = if progress.mergeable {
        Some("cyan")
    } else if progress.cell(Stage::Merged) == Cell::Done {
        Some("purple")
    } else {
        None
    };
    let mut out = Vec::new();
    let mut previous: Option<Stage> = None;
    for stage in Stage::ALL {
        let cell = progress.cell(stage);
        let (glyph, color) = look_of(cell);
        let color = match tone {
            Some(tone) if color != "grey" && cell != Cell::Failed => tone,
            Some(_) | None => color,
        };
        if previous.is_some_and(|before| before.group() != stage.group()) {
            out.push(bar_cell("│", "grey"));
        }
        out.push(bar_cell(glyph, color));
        previous = Some(stage);
    }
    out
}

/// The bar's glyphs without colour.
#[must_use]
pub fn bar_text(cells: &[BarCell]) -> String {
    cells.iter().map(|cell| cell.glyph.as_str()).collect()
}

fn is_env_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
    })
}

/// A command's leading words up to the first flag, assignment or quote, at most four.
fn command_label(command: &str) -> String {
    command
        .split_whitespace()
        .skip_while(|word| is_env_assignment(word))
        .take_while(|word| !word.starts_with('-') && !word.contains(['=', ':', '\'', '"', '$']))
        .take(4)
        .collect::<Vec<_>>()
        .join(" ")
}

const TASK_RUNNERS: [&str; 6] = ["just", "make", "task", "nx", "turbo", "mise"];
const PACKAGE_MANAGERS: [&str; 4] = ["bun", "npm", "pnpm", "yarn"];
const EXEC_WORDS: [&str; 4] = ["run", "x", "exec", "dlx"];
const VALUE_FLAGS: [&str; 20] = [
    "-C",
    "-f",
    "-d",
    "-w",
    "--justfile",
    "--working-directory",
    "--directory",
    "-j",
    "-E",
    "-l",
    "--file",
    "--filter",
    "--cwd",
    "--prefix",
    "--manifest-path",
    "--config",
    "--color",
    "-Z",
    "--workspace",
    "--set",
];

/// The words after a runner that are not flags (nor flag values).
fn runner_args<'word>(words: &[&'word str]) -> Vec<&'word str> {
    let mut out = Vec::new();
    let mut skip = false;
    for word in words {
        if skip {
            skip = false;
        } else if VALUE_FLAGS.contains(word) {
            skip = true;
        } else if !word.starts_with('-') {
            out.push(*word);
        }
    }
    out
}

/// Task runners and check tools, and whether the word after one names what it runs.
const CHECK_TOOLS: [(&str, bool); 15] = [
    ("just", true),
    ("make", true),
    ("task", true),
    ("nx", true),
    ("turbo", true),
    ("mise", true),
    ("cargo", true),
    ("go", true),
    ("vitest", false),
    ("jest", false),
    ("tsc", false),
    ("eslint", false),
    ("ruff", true),
    ("pytest", false),
    ("mypy", false),
];

/// Whether `name` is a tool or package manager whose arguments say what it runs.
pub(crate) fn is_check_runner(name: &str) -> bool {
    PACKAGE_MANAGERS.contains(&name) || CHECK_TOOLS.iter().any(|(tool, _)| *tool == name)
}

/// What a check runs, whatever its arguments: `cargo test`, `just check`, `nx lint`, `vitest`. A later pass of the same
/// family covers a failure. A command with no known tool is its own family, so only its own pass covers it. So is one whose
/// target is not clear: several targets, or a wrapper.
pub(crate) fn check_family(command: &str) -> String {
    let words: Vec<&str> = command
        .split_whitespace()
        .filter(|word| !is_env_assignment(word) && !word.starts_with('+'))
        .collect();
    let tool = |word: &str| {
        CHECK_TOOLS
            .iter()
            .copied()
            .find(|(name, _)| word.rsplit('/').next() == Some(name))
    };
    let found = words
        .iter()
        .enumerate()
        .find_map(|(at, word)| Some((at, tool(word)?)))
        .or_else(|| {
            words
                .iter()
                .position(|word| PACKAGE_MANAGERS.contains(word))
                .and_then(|at| Some((at, (*words.get(at)?, true))))
        });
    let Some((at, (name, takes_verb))) = found else {
        return words.join(" ");
    };
    if !takes_verb {
        return name.to_owned();
    }
    let rest = words.get(at.saturating_add(1)..).unwrap_or_default();
    let args = runner_args(rest);
    if MULTI_TARGET.contains(&name) {
        let targets: Vec<&str> = args
            .iter()
            .copied()
            .skip_while(|word| EXEC_WORDS.contains(word))
            .collect();
        return format!("{name} {}", targets.join(" "));
    }
    if name == "mise" && rest.contains(&":::") {
        return words.join(" ");
    }
    let mut verbs = args
        .iter()
        .copied()
        .skip_while(|word| EXEC_WORDS.contains(word));
    let verb = match verbs.next() {
        // `nx affected -t lint` and `nx run app:lint` both run the target
        Some("affected" | "run-many") => target_of(rest),
        Some("workspace" | "xtask") => None,
        Some(first) if name == "mise" && !rest.contains(&"run") => {
            (!rest.iter().any(|word| EXEC_WORDS.contains(word))).then_some(first)
        }
        // `app:lint[:config]` is an nx target; elsewhere a colon is part of the script's name
        Some(first) if name == "nx" => Some(first.split(':').nth(1).unwrap_or(first)),
        first => first,
    };
    verb.map_or_else(|| words.join(" "), |verb| format!("{name} {verb}"))
}

/// Runners that take several targets in one command, so every argument names what they run.
const MULTI_TARGET: [&str; 4] = ["just", "make", "task", "turbo"];

/// The value of nx's target flag, when it names one target.
fn target_of<'a>(words: &[&'a str]) -> Option<&'a str> {
    words
        .iter()
        .enumerate()
        .find_map(|(at, word)| match word.split_once('=') {
            Some(("-t" | "--target" | "--targets", value)) => Some(value),
            None if ["-t", "--target", "--targets"].contains(word)
                && words
                    .get(at.saturating_add(2))
                    .is_none_or(|next| next.starts_with('-')) =>
            {
                words.get(at.saturating_add(1)).copied()
            }
            _ => None,
        })
}

/// The group a check command belongs to, for display: the task it runs, so `nix develop --command just check` and `just check` are
/// both `check`. Other commands group under their label.
fn command_group(command: &str) -> String {
    let words: Vec<&str> = command
        .split_whitespace()
        .filter(|word| !is_env_assignment(word))
        .collect();
    if let Some(at) = words
        .iter()
        .position(|word| TASK_RUNNERS.contains(word) || PACKAGE_MANAGERS.contains(word))
    {
        let rest = runner_args(words.get(at.saturating_add(1)..).unwrap_or_default());
        let is_manager = words
            .get(at)
            .is_some_and(|word| PACKAGE_MANAGERS.contains(word));
        let task = match rest.first() {
            Some(first) if is_manager && EXEC_WORDS.contains(first) => rest.get(1),
            first => first,
        };
        if let Some(task) =
            task.filter(|task| !task.is_empty() && !task.contains(['=', '\'', '"', '$']))
        {
            return (*task).to_owned();
        }
    }
    let label = command_label(&words.join(" "));
    if !label.is_empty() {
        return label;
    }
    command.split_whitespace().next().unwrap_or("?").to_owned()
}
