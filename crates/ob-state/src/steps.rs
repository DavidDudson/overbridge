//! The step list of a workspace: what this piece of work owes, and how far each step has got.
//!
//! [`steps_of`] reads the progress bar's cells for the steps the bar already has, and [`StepFacts`] for the rest. Every
//! step is always listed; one the work does not owe says why.

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::progress::{
    Cell, LocalCheck, LocalFacts, Progress, Stage, check_fix_detail, recorded_checks,
};

/// What kind of work the item is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum WorkKind {
    #[default]
    Feature,
    Bug,
    Spike,
    Performance,
}

/// More labels and title types that make an item a kind of work, beside the built-in ones.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct KindWords {
    pub kind: WorkKind,
    /// Item labels, or conventional title types (`perf` of `perf(gh): …`), matched without regard to case.
    pub words: Vec<String>,
}

/// The built-in words, the most specific kind first.
const KIND_WORDS: [(WorkKind, &[&str]); 3] = [
    (WorkKind::Spike, &["spike"]),
    (WorkKind::Performance, &["performance", "perf"]),
    (WorkKind::Bug, &["bug", "fix"]),
];

/// The type of a conventional title: `perf` of `perf(gh)!: …`.
fn title_type(title: &str) -> Option<&str> {
    let (head, _) = title.split_once(':')?;
    let word = head.split(['(', '!']).next()?.trim();

    (!word.is_empty() && !word.contains(' ')).then_some(word)
}

impl WorkKind {
    /// The kind the item's labels and title name; [`Self::Feature`] when they name none.
    #[must_use]
    pub fn of<Label: AsRef<str>>(labels: &[Label], title: &str, more: &[KindWords]) -> Self {
        let named: Vec<&str> = labels
            .iter()
            .map(AsRef::as_ref)
            .chain(title_type(title))
            .collect();
        let is_named = |word: &str| named.iter().any(|name| name.eq_ignore_ascii_case(word));

        KIND_WORDS
            .iter()
            .find(|(kind, words)| {
                words.iter().any(|word| is_named(word))
                    || more
                        .iter()
                        .filter(|entry| entry.kind == *kind)
                        .any(|entry| entry.words.iter().any(|word| is_named(word)))
            })
            .map_or(Self::Feature, |(kind, _)| *kind)
    }
}

/// The before and after benchmarks the receipts owe.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BenchmarkFacts {
    /// Some before runs are recorded.
    pub started: bool,
    /// Every owed before side has its runs.
    pub before: bool,
    /// Every owed after side has its runs.
    pub after: bool,
    /// When the before runs were first seen with no after run, epoch ms.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline_at: Option<u64>,
    /// Why the user accepted shipping without the benchmarks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waived: Option<String>,
}

/// What the receipts manifest owes and holds, as `pr receipts` last read it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReceiptFacts {
    /// Entries of every kind.
    pub entries: u32,
    /// Screenshots and recordings owed, and how many are captured or waived.
    pub captures: u32,
    pub captured: u32,
    pub waived: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub benchmark: Option<BenchmarkFacts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_at: Option<u64>,
}

/// What `ship prepare` read of the branch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ShipFacts {
    /// The user reviews locally before the PR.
    pub local_review: bool,
    /// The kinds of change that need approval.
    pub approvals: Vec<String>,
    /// The diff changes files other than docs.
    pub code: bool,
    /// The diff changes docs.
    pub docs: bool,
}

/// What the tools recorded for the steps the progress bar does not have.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StepRecord {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receipts: Option<ReceiptFacts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ship: Option<ShipFacts>,
    /// When a proposal batch was last cleared, epoch ms.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposed_at: Option<u64>,
}

impl ReceiptFacts {
    /// Every repo's manifest as one: owed counts add up, and a side is done only when every repo's is.
    fn together(each: &[&Self]) -> Option<Self> {
        let sum = |count: fn(&Self) -> u32| {
            each.iter()
                .map(|one| count(one))
                .fold(0, u32::saturating_add)
        };
        let owing: Vec<&&Self> = each.iter().filter(|one| one.entries > 0).collect();
        let benchmarks: Vec<&BenchmarkFacts> = each
            .iter()
            .filter_map(|one| one.benchmark.as_ref())
            .collect();

        (!each.is_empty()).then(|| Self {
            entries: sum(|one| one.entries),
            captures: sum(|one| one.captures),
            captured: sum(|one| one.captured),
            waived: sum(|one| one.waived),
            benchmark: BenchmarkFacts::together(&benchmarks),
            published_at: owing
                .iter()
                .map(|one| one.published_at)
                .collect::<Option<Vec<_>>>()
                .and_then(|times| times.into_iter().max()),
        })
    }
}

impl BenchmarkFacts {
    fn together(each: &[&Self]) -> Option<Self> {
        let first = each.first()?;
        let owed: Vec<&&Self> = each.iter().filter(|one| one.waived.is_none()).collect();

        if owed.is_empty() {
            return Some((*first).clone());
        }
        Some(Self {
            started: owed.iter().any(|one| one.started),
            before: owed.iter().all(|one| one.before),
            after: owed.iter().all(|one| one.after),
            baseline_at: owed
                .iter()
                .map(|one| one.baseline_at)
                .collect::<Option<Vec<_>>>()
                .and_then(|times| times.into_iter().max()),
            waived: None,
        })
    }
}

impl ShipFacts {
    fn together(each: &[&Self]) -> Option<Self> {
        (!each.is_empty()).then(|| Self {
            local_review: each.iter().any(|one| one.local_review),
            approvals: each
                .iter()
                .flat_map(|one| one.approvals.iter().cloned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            code: each.iter().any(|one| one.code),
            docs: each.iter().any(|one| one.docs),
        })
    }
}

/// What one repo's tools recorded.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct RepoRecord {
    #[serde(skip_serializing_if = "Option::is_none")]
    receipts: Option<ReceiptFacts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ship: Option<ShipFacts>,
}

/// The record as the progress facts keep it.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Stored {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    repos: BTreeMap<String, RepoRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    proposed_at: Option<u64>,
}

impl Stored {
    fn in_facts(facts: &serde_json::Value) -> Self {
        facts
            .get(RECORD_KEY)
            .and_then(|held| Self::deserialize(held).ok())
            .unwrap_or_default()
    }

    fn write(&self, facts: &mut serde_json::Value) {
        if !facts.is_object() {
            *facts = serde_json::json!({});
        }
        if let (Some(root), Ok(held)) = (facts.as_object_mut(), serde_json::to_value(self)) {
            root.entry("v").or_insert_with(|| FACTS_VERSION.into());
            root.insert(RECORD_KEY.to_owned(), held);
        }
    }
}

/// The key of the record in the progress facts.
const RECORD_KEY: &str = "steps";
/// The version of the progress facts the record sits in.
const FACTS_VERSION: u64 = 2;

impl StepRecord {
    /// The record the progress facts hold, every repo's receipts and branch taken together.
    #[must_use]
    pub fn in_facts(facts: &serde_json::Value) -> Self {
        let held = Stored::in_facts(facts);
        let receipts: Vec<&ReceiptFacts> = held
            .repos
            .values()
            .filter_map(|repo| repo.receipts.as_ref())
            .collect();
        let ships: Vec<&ShipFacts> = held
            .repos
            .values()
            .filter_map(|repo| repo.ship.as_ref())
            .collect();

        Self {
            receipts: ReceiptFacts::together(&receipts),
            ship: ShipFacts::together(&ships),
            proposed_at: held.proposed_at,
        }
    }

    /// Change what one repo recorded in the progress facts, keeping every other fact.
    pub fn update_in(facts: &mut serde_json::Value, repo: &str, change: impl FnOnce(Self) -> Self) {
        let mut held = Stored::in_facts(facts);
        let slot = held.repos.remove(repo).unwrap_or_default();
        let changed = change(Self {
            receipts: slot.receipts,
            ship: slot.ship,
            proposed_at: None,
        });

        held.repos.insert(
            repo.to_owned(),
            RepoRecord {
                receipts: changed.receipts,
                ship: changed.ship,
            },
        );
        held.write(facts);
    }

    /// Keep that a proposal batch was cleared at `at_ms`.
    pub fn mark_proposed(facts: &mut serde_json::Value, at_ms: u64) {
        let mut held = Stored::in_facts(facts);

        held.proposed_at = Some(at_ms);
        held.write(facts);
    }

    /// With the manifest as `pr receipts` just read it. The first read of a full baseline with no after run is kept as the
    /// proof that the baseline came first.
    #[must_use]
    pub fn with_receipts(self, mut read: ReceiptFacts, at_ms: u64, published: bool) -> Self {
        let held = self.receipts.as_ref();

        if let Some(bench) = read.benchmark.as_mut() {
            bench.baseline_at = held
                .and_then(|each| each.benchmark.as_ref()?.baseline_at)
                .or_else(|| (bench.before && !bench.after).then_some(at_ms));
        }
        // the PR holds what was published only while the manifest still reads the same
        read.published_at = held.and_then(|each| each.published_at);
        let unchanged = held == Some(&read);
        read.published_at = published
            .then_some(at_ms)
            .or_else(|| read.published_at.filter(|_| unchanged));

        Self {
            receipts: Some(read),
            ..self
        }
    }
}

/// The agent's mark that the work ended with no PR to ship.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndMark {
    pub reason: String,
    /// The items it filed.
    pub follow_ups: usize,
}

/// The user's local review.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UserReview {
    #[default]
    NotAsked,
    Waiting,
    Approved,
}

/// The local gates with a recorded run, which a merged PR's bar no longer tells apart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Evidence {
    pub checked: bool,
    pub reviewed: bool,
}

impl Evidence {
    /// What a workspace's local facts file records.
    #[must_use]
    pub fn in_facts(facts: &serde_json::Value) -> Self {
        let checked = facts
            .get("checks")
            .and_then(serde_json::Value::as_object)
            .is_some_and(|runs| runs.values().any(|run| run.get("okAt").is_some()));

        Self {
            checked,
            reviewed: facts.get("review").is_some_and(|mark| !mark.is_null()),
        }
    }
}

/// What is still open on a step, for its one line of detail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepNotes {
    /// The checks still failing, such as `lint, test`.
    pub failing_checks: String,
    /// Every recorded check command, the failing ones first.
    pub checks: Vec<LocalCheck>,
    /// Review findings neither fixed nor skipped.
    pub open_findings: u32,
}

impl StepNotes {
    #[must_use]
    pub fn of(local: &LocalFacts) -> Self {
        Self {
            failing_checks: check_fix_detail(local),
            checks: recorded_checks(local),
            open_findings: local.review.map_or(0, |review| {
                review
                    .findings
                    .saturating_sub(review.fixed.unwrap_or(0))
                    .saturating_sub(review.skipped.unwrap_or(0))
            }),
        }
    }
}

/// Everything [`steps_of`] reads beside the progress bar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepFacts {
    pub kind: WorkKind,
    pub notes: StepNotes,
    pub end: Option<EndMark>,
    pub record: StepRecord,
    pub user_review: UserReview,
    /// A proposal batch waits on the user.
    pub proposal_pending: bool,
    pub evidence: Evidence,
}

/// One step, in the order the work takes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StepKey {
    Plan,
    Baseline,
    Implement,
    Benchmark,
    Checks,
    Captures,
    Receipts,
    Review,
    UserReview,
    Proposals,
    Pr,
    Ci,
    AiReview,
    HumanReview,
    Merge,
    Outcome,
    FollowUps,
}

impl StepKey {
    pub const ALL: [Self; 17] = [
        Self::Plan,
        Self::Baseline,
        Self::Implement,
        Self::Benchmark,
        Self::Checks,
        Self::Captures,
        Self::Receipts,
        Self::Review,
        Self::UserReview,
        Self::Proposals,
        Self::Pr,
        Self::Ci,
        Self::AiReview,
        Self::HumanReview,
        Self::Merge,
        Self::Outcome,
        Self::FollowUps,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Baseline => "baseline benchmark",
            Self::Implement => "implement",
            Self::Benchmark => "after benchmark",
            Self::Checks => "checks",
            Self::Captures => "screenshots and recordings",
            Self::Receipts => "receipts published",
            Self::Review => "review and fixes",
            Self::UserReview => "local review",
            Self::Proposals => "comment and docs proposals",
            Self::Pr => "PR",
            Self::Ci => "CI",
            Self::AiReview => "AI review",
            Self::HumanReview => "human review",
            Self::Merge => "merge",
            Self::Outcome => "posted outcome",
            Self::FollowUps => "follow-ups filed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StepState {
    Pending,
    Running,
    Done,
    Failed,
    Skipped,
    NotNeeded,
}

impl StepState {
    const fn is_settled(self) -> bool {
        matches!(self, Self::Done | Self::Skipped)
    }
}

/// A step's state, and why when the state alone does not explain it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub key: StepKey,
    pub state: StepState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The step list and how far along it is. Every step that applies weighs the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Steps {
    list: Vec<Step>,
    done: usize,
    total: usize,
    current: Option<StepKey>,
}

impl Steps {
    /// Every step in order, those not needed included.
    #[must_use]
    pub fn list(&self) -> &[Step] {
        &self.list
    }

    /// Steps done or skipped.
    #[must_use]
    pub const fn done(&self) -> usize {
        self.done
    }

    /// Steps that apply.
    #[must_use]
    pub const fn total(&self) -> usize {
        self.total
    }

    /// The first step running or failed, else the first pending one.
    #[must_use]
    pub const fn current(&self) -> Option<StepKey> {
        self.current
    }

    /// Such as `6 of 11 · checks`.
    #[must_use]
    pub fn headline(&self) -> String {
        let count = format!("{} of {}", self.done, self.total);

        match self.current {
            Some(step) => format!("{count} · {}", step.label()),
            None => count,
        }
    }
}

type Told = (StepState, Option<String>);

const fn plain(state: StepState) -> Told {
    (state, None)
}

fn because(state: StepState, reason: &str) -> Told {
    (state, Some(reason.to_owned()))
}

fn unneeded(reason: &str) -> Told {
    because(StepState::NotNeeded, reason)
}

/// One step from a gate and the fixes it asked for.
fn from_cells(cells: &[Cell], not_applicable: &str) -> Told {
    let has = |want: Cell| cells.contains(&want);

    match cells.first() {
        _ if has(Cell::Failed) => plain(StepState::Failed),
        _ if has(Cell::Running) => plain(StepState::Running),
        Some(Cell::NotApplicable) => unneeded(not_applicable),
        Some(Cell::Skipped) => because(StepState::Skipped, "passed over"),
        Some(Cell::Done | Cell::Clean) => plain(StepState::Done),
        Some(Cell::Pending | Cell::Running | Cell::Failed) | None => plain(StepState::Pending),
    }
}

struct Derivation<'facts> {
    progress: &'facts Progress,
    facts: &'facts StepFacts,
}

impl Derivation<'_> {
    fn cells(&self, stages: &[Stage], not_applicable: &str) -> Told {
        let cells: Vec<Cell> = stages
            .iter()
            .map(|stage| self.progress.cell(*stage))
            .collect();

        from_cells(&cells, not_applicable)
    }

    fn has_pr(&self) -> bool {
        matches!(
            self.progress.cell(Stage::Pr),
            Cell::Done | Cell::Running | Cell::Failed
        )
    }

    /// A PR was opened, whether or not it is still open.
    fn opened(&self) -> bool {
        self.progress.closed || self.has_pr()
    }

    /// Whether a merged PR's step has nothing on record to show it ran.
    fn unrecorded(&self, key: StepKey) -> bool {
        let evidence = self.facts.evidence;

        (key == StepKey::Checks && !evidence.checked)
            || (key == StepKey::Review && !evidence.reviewed)
    }

    /// A closed PR was opened, and waits on nothing more.
    fn closed(&self, key: StepKey) -> Option<Told> {
        if !self.progress.closed {
            return None;
        }
        if key == StepKey::Pr {
            return Some(plain(StepState::Done));
        }

        matches!(key, StepKey::Ci | StepKey::AiReview | StepKey::HumanReview)
            .then(|| unneeded("the PR was closed"))
    }

    /// Why the work has no code to ship, when it has none.
    fn no_code(&self) -> Option<String> {
        if self.has_pr() {
            return None;
        }
        match (&self.facts.end, self.facts.kind) {
            (Some(end), _) => Some(format!("ended with no PR: {}", end.reason)),
            (None, WorkKind::Spike) => Some("a spike ends at its posted outcome".to_owned()),
            (None, WorkKind::Feature | WorkKind::Bug | WorkKind::Performance) => None,
        }
    }

    /// The benchmarks owed: what the receipts say, or both for a performance item with no receipts read yet.
    fn benchmark(&self) -> Option<BenchmarkFacts> {
        self.facts.record.receipts.as_ref().map_or_else(
            || (self.facts.kind == WorkKind::Performance).then(BenchmarkFacts::default),
            |receipts| receipts.benchmark.clone(),
        )
    }

    fn baseline(&self) -> Told {
        let Some(bench) = self.benchmark() else {
            return unneeded("no receipt owes a benchmark");
        };

        match bench {
            BenchmarkFacts {
                waived: Some(why), ..
            } => (StepState::Skipped, Some(why)),
            BenchmarkFacts {
                baseline_at: Some(_),
                ..
            }
            | BenchmarkFacts {
                before: true,
                after: false,
                ..
            } => plain(StepState::Done),
            BenchmarkFacts { after: true, .. } => {
                because(StepState::Failed, "not recorded before the after benchmark")
            }
            BenchmarkFacts { started: true, .. } => plain(StepState::Running),
            BenchmarkFacts { .. } => plain(StepState::Pending),
        }
    }

    fn after_benchmark(&self) -> Told {
        let Some(bench) = self.benchmark() else {
            return unneeded("no receipt owes a benchmark");
        };

        match (&bench.waived, bench.after, self.baseline().0) {
            (Some(why), _, _) => (StepState::Skipped, Some(why.clone())),
            (None, true, StepState::Done) => plain(StepState::Done),
            (None, true, _) => because(StepState::Pending, "waits on a baseline"),
            (None, false, _) => plain(StepState::Pending),
        }
    }

    fn captures(&self) -> Told {
        let Some(receipts) = self
            .facts
            .record
            .receipts
            .as_ref()
            .filter(|each| each.captures > 0)
        else {
            return unneeded("no receipt owes one");
        };
        let settled = receipts.captured.saturating_add(receipts.waived);

        if settled < receipts.captures {
            plain(if receipts.captured > 0 {
                StepState::Running
            } else {
                StepState::Pending
            })
        } else if receipts.captured == 0 {
            because(StepState::Skipped, "waived")
        } else {
            plain(StepState::Done)
        }
    }

    fn receipts(&self) -> Told {
        match &self.facts.record.receipts {
            Some(receipts) if receipts.entries > 0 => plain(if receipts.published_at.is_some() {
                StepState::Done
            } else {
                StepState::Pending
            }),
            Some(_) | None => unneeded("no receipts owed"),
        }
    }

    fn user_review(&self) -> Told {
        let asked = self
            .facts
            .record
            .ship
            .as_ref()
            .map(|ship| ship.local_review);

        match (self.facts.user_review, asked) {
            (UserReview::Approved, _) => plain(StepState::Done),
            (_, Some(false)) => unneeded("this repo asks for no local review"),
            _ if self.opened() => because(StepState::Skipped, "the PR opened without it"),
            (UserReview::Waiting, _) => plain(StepState::Running),
            (UserReview::NotAsked, _) => plain(StepState::Pending),
        }
    }

    fn proposals(&self) -> Told {
        if self.facts.proposal_pending {
            return plain(StepState::Running);
        }
        if self.facts.record.proposed_at.is_some() {
            return plain(StepState::Done);
        }
        if let Some(ship) = &self.facts.record.ship {
            let touched = ship.approvals.iter().any(|kind| match kind.as_str() {
                "comments" => ship.code,
                _ => ship.docs,
            });

            if ship.approvals.is_empty() {
                return unneeded("no kind of change needs approval");
            }
            if !touched {
                return unneeded("the diff touches nothing that needs approval");
            }
        }

        if self.opened() {
            unneeded("nothing was proposed")
        } else {
            plain(StepState::Pending)
        }
    }

    fn merge(&self) -> Told {
        if self.progress.closed {
            unneeded("the PR was closed")
        } else if self.progress.cell(Stage::Merged) == Cell::Done {
            plain(StepState::Done)
        } else if self.progress.cell(Stage::SyncMain) == Cell::Failed {
            because(StepState::Failed, "behind the base branch or conflicting")
        } else {
            plain(StepState::Pending)
        }
    }

    fn outcome(&self) -> Told {
        match (&self.facts.end, self.facts.kind) {
            (Some(_), _) => plain(StepState::Done),
            (None, WorkKind::Spike) if !self.has_pr() => plain(StepState::Pending),
            (None, _) => unneeded("the PR is the outcome"),
        }
    }

    fn follow_ups(&self) -> Told {
        match (&self.facts.end, self.facts.kind) {
            (Some(end), _) if end.follow_ups > 0 => plain(StepState::Done),
            (Some(_), _) => unneeded("none filed"),
            (None, WorkKind::Spike) if !self.has_pr() => plain(StepState::Pending),
            (None, _) => unneeded("the PR is the outcome"),
        }
    }

    fn told(&self, key: StepKey) -> Told {
        match key {
            StepKey::Plan => self.cells(&[Stage::Plan], "no plan"),
            StepKey::Baseline => self.baseline(),
            StepKey::Implement => self.cells(&[Stage::Implement], "no code"),
            StepKey::Benchmark => self.after_benchmark(),
            StepKey::Checks => self.cells(&[Stage::Check, Stage::CheckFix], "no checks"),
            StepKey::Captures => self.captures(),
            StepKey::Receipts => self.receipts(),
            StepKey::Review => self.cells(&[Stage::Review, Stage::ReviewFix], "no review"),
            StepKey::UserReview => self.user_review(),
            StepKey::Proposals => self.proposals(),
            StepKey::Pr => self.cells(&[Stage::Pr], "no PR"),
            StepKey::Ci => self.cells(&[Stage::Ci, Stage::CiFix], "the PR runs no checks"),
            StepKey::AiReview => {
                self.cells(&[Stage::AiReview, Stage::AiFix], "no AI reviewer on the PR")
            }
            StepKey::HumanReview => self.cells(
                &[Stage::HumanReview, Stage::HumanFix],
                "the PR needs no review",
            ),
            StepKey::Merge => self.merge(),
            StepKey::Outcome => self.outcome(),
            StepKey::FollowUps => self.follow_ups(),
        }
    }

    fn step(&self, key: StepKey, no_code: Option<&str>, merged: bool) -> Step {
        // a spike is planned; work that ended with no PR owes no plan it never made
        let own = match key {
            StepKey::Plan => self.facts.end.is_some(),
            StepKey::Outcome | StepKey::FollowUps => false,
            StepKey::Baseline
            | StepKey::Implement
            | StepKey::Benchmark
            | StepKey::Checks
            | StepKey::Captures
            | StepKey::Receipts
            | StepKey::Review
            | StepKey::UserReview
            | StepKey::Proposals
            | StepKey::Pr
            | StepKey::Ci
            | StepKey::AiReview
            | StepKey::HumanReview
            | StepKey::Merge => true,
        };
        let told = self.closed(key).unwrap_or_else(|| self.told(key));
        let without = || because(StepState::Skipped, "merged without it");
        let (state, reason) = match (told.0, no_code) {
            (StepState::Done, _) if merged && self.unrecorded(key) => without(),
            (StepState::Done, _) => told,
            // a batch waiting on the user waits whatever the work ships
            (StepState::Running, _) if !merged && key == StepKey::Proposals => told,
            (_, Some(why)) if own => unneeded(why),
            (StepState::Pending | StepState::Running | StepState::Failed, _) if merged => without(),
            (
                StepState::Pending
                | StepState::Running
                | StepState::Failed
                | StepState::Skipped
                | StepState::NotNeeded,
                _,
            ) => told,
        };

        let reason = reason.or_else(|| self.detail(key, state));

        Step { key, state, reason }
    }

    /// What is left of a step the state alone does not explain.
    fn detail(&self, key: StepKey, state: StepState) -> Option<String> {
        if !matches!(
            state,
            StepState::Pending | StepState::Running | StepState::Failed
        ) {
            return None;
        }
        let notes = &self.facts.notes;
        match key {
            StepKey::Checks => (state == StepState::Failed && !notes.failing_checks.is_empty())
                .then(|| format!("failing {}", notes.failing_checks)),
            StepKey::Review => {
                let open = notes.open_findings;
                let plural = if open == 1 { "" } else { "s" };

                (open > 0).then(|| format!("{open} finding{plural} open"))
            }
            StepKey::Benchmark => (self.baseline().0 == StepState::Done)
                .then(|| "after benchmark still to run".to_owned()),
            StepKey::Captures => self.facts.record.receipts.as_ref().map(|receipts| {
                let settled = receipts.captured.saturating_add(receipts.waived);

                format!("{settled} of {} captured", receipts.captures)
            }),
            StepKey::Proposals | StepKey::UserReview => {
                (state == StepState::Running).then(|| "waiting on you".to_owned())
            }
            StepKey::Plan
            | StepKey::Baseline
            | StepKey::Implement
            | StepKey::Receipts
            | StepKey::Pr
            | StepKey::Ci
            | StepKey::AiReview
            | StepKey::HumanReview
            | StepKey::Merge
            | StepKey::Outcome
            | StepKey::FollowUps => None,
        }
    }
}

/// The steps of the work `progress` draws.
#[must_use]
pub fn steps_of(progress: &Progress, facts: &StepFacts) -> Steps {
    let derivation = Derivation { progress, facts };
    let no_code = derivation.no_code();
    let merged = progress.cell(Stage::Merged) == Cell::Done;
    let list: Vec<Step> = StepKey::ALL
        .into_iter()
        .map(|key| derivation.step(key, no_code.as_deref(), merged))
        .collect();
    let first = |wanted: &[StepState]| {
        list.iter()
            .find(|step| wanted.contains(&step.state))
            .map(|step| step.key)
    };

    Steps {
        done: list.iter().filter(|step| step.state.is_settled()).count(),
        total: list
            .iter()
            .filter(|step| step.state != StepState::NotNeeded)
            .count(),
        current: first(&[StepState::Running, StepState::Failed])
            .or_else(|| first(&[StepState::Pending])),
        list,
    }
}
