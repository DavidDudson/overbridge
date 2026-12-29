//! The workspace state machine.
//!
//! A workspace is the product of orthogonal regions that each hold exactly one state: the agent, the local phase, CI, review,
//! merge and watch, plus a set of pending items for the user. [`step()`] is the pure transition function over an [`Event`];
//! [`card()`] derives the one headline and the chips a card shows, with labels, glyphs and colours read from a [`Registry`].

mod adapt;
mod card;
mod config;
mod event;
mod finish;
mod gauge;
mod group;
mod kind;
mod label;
mod limits;
mod model;
pub mod natural;
mod progress;
mod registry;
mod step;
mod steps;

pub use adapt::{
    AgentFacts, CheckFacts, Derived, Facts, Marks, PhaseFacts, PrFacts, WatchFacts, derive, replay,
};
pub use card::{Card, Line, at_rest, card};
pub use config::StateSection;
pub use event::{
    CheckEvent, CiEvent, Event, GhEvent, Hook, MarkEvent, PhaseEvent, PhaseSet, UserEvent,
    WatchEvent,
};
pub use finish::{Finish, FinishFacts, Finisher, finish_of, standing};
pub use gauge::{Gauge, gauge_of};
pub use group::{
    Block, Flags, Group, GroupFacts, Held, REVIEWS, Rank, busy_headline, check_name, group_of,
    order, rank_of,
};
pub use kind::{CheckKind, ProblemPr, check_kind, problem_count};
pub use label::{Headline, card_id, sidebar_label};
pub use limits::{Limit, Limits};
pub use model::{
    Agent, Blocker, CheckRun, Ci, Merge, Pending, PendingKind, Phase, Review, ReviewRun, State,
    Watch,
};
pub use progress::{
    BarCell, Cell, CheckOutcome, CheckResult, Decision, Layer, LocalCheck, LocalFacts, LocalPhase,
    PhaseRecord, PrStatus, Progress, ProgressFacts, ProgressPr, ReviewFacts, Reviewer,
    ReviewerName, ReviewerState, Segment, Stage, StageGroup, bar, bar_text, least_advanced,
    progress_of, raw_cells, segments,
};
pub use registry::{Class, Override, Registry, Row};
pub use step::{Illegal, Region, step};
pub use steps::{
    BenchmarkFacts, EndMark, Evidence, KindWords, ReceiptFacts, ShipFacts, Step, StepFacts,
    StepKey, StepNotes, StepRecord, StepState, Steps, UserReview, WorkKind, steps_of,
};
