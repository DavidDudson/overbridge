//! The views of the @perf Stats pane. Each view is pure: rows and a screen description in, screen rows out.

mod calls;
mod commands;
mod dash_builder;
mod dash_rows;
mod dash_sections;
mod dashboard;
mod denials;
mod errors;
mod findings;
mod fmt;
mod frame;
pub mod gui;
mod hooks;
mod human;
mod machine;
mod marks;
mod procs;
mod review;
mod sessions;
mod text;
mod timeouts;
mod usage;
mod views;
mod whole;

pub use calls::CallRow;
pub use commands::{
    COMMAND_COLUMNS, COMMAND_DEFAULT, COMMAND_PRESETS, CommandRow, CommandSource, FilterNote,
    list_commands, render_commands,
};
pub use dash_builder::{DashTable, DashboardExtra};
pub use dash_rows::{
    CheckPressure, CycleRow, HourPressure, IdleWorkspace, PrRow, ReclaimRow, StageTally, TaskRow,
    WaitsMs,
};
pub use dashboard::{
    Compaction, Cost, DashboardView, GroupTally, SkillCost, Subagents, Summary, Tally, Tokens,
    dashboard_max_offset, dashboard_view, render_dashboard,
};
pub use denials::{
    DENIAL_COLUMNS, DENIAL_DEFAULT, DENIAL_PRESETS, DenialRow, list_denials, render_denials,
};
pub use errors::{
    ERROR_COLUMNS, ERROR_DEFAULT, ERROR_PRESETS, ErrorOp, ErrorRow, ErrorsScreen, list_errors,
    render_errors,
};
pub use findings::{
    FINDING_COLUMNS, FINDING_DEFAULT, FINDING_PRESETS, FindingRow, FindingsMatrix, FindingsMode,
    FindingsTotals, list_findings, render_findings,
};
pub use frame::{ListCursor, VIEW_CHROME, ViewFrame};
pub use hooks::{
    HOOK_COLUMNS, HOOK_DEFAULT, HOOK_PRESETS, HookExtras, HookOffender, HookRow, list_hooks,
    render_hooks,
};
pub use human::{
    HUMAN_COLUMNS, HUMAN_DEFAULT, HUMAN_PRESETS, HumanInput, HumanScreen, HumanStats, list_human,
    render_human,
};
pub use machine::{MachineFrame, MachineLast, MachineStats, MachineView, render_machine};
pub use procs::{
    GroupKind, PROC_COLUMNS, PROC_DEFAULT, PROC_PRESETS, ProcNode, ProcRow, ProcsState,
    SubagentNode, UsageGroup, UsageSnapshot, proc_rows, render_procs,
};
pub use review::{
    FindingNote, PanelReviewer, REVIEWER_COLUMNS, REVIEWER_DEFAULT, REVIEWER_PRESETS, RUN_COLUMNS,
    RUN_DEFAULT, RUN_PRESETS, ReviewList, ReviewScope, ReviewerRow, RunRow, SeverityCounts,
    SkippedWhy, list_reviewers, list_runs, render_review,
};
pub use sessions::{
    REPO_COLUMNS, REPO_DEFAULT, RepoGroup, RepoSummary, SESSIONS_CHROME, WORKSPACE_COLUMNS,
    WORKSPACE_DEFAULT, WorkspaceSummary, list_repos, list_sessions, render_repos, render_sessions,
};
pub use timeouts::{
    TIMEOUT_COLUMNS, TIMEOUT_DEFAULT, TIMEOUT_PRESETS, TimeoutRow, list_timeouts, render_timeouts,
};
pub use usage::{
    LimitLast, LimitStats, LimitsView, Stat, USAGE_COLUMNS, USAGE_DEFAULT, USAGE_PRESETS,
    UsageFrame, UsageRow, list_usage, render_usage,
};
pub use views::{Views, ViewsError, WINDOWS, Window};
