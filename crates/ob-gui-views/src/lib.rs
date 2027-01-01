//! The data views of the GUI (top, PR triage, turns, requests, stats, finished), free of any toolkit.
//!
//! A view reads `GET /view/<path>` through [`Fetch`] and re-reads it when an `event: changed` frame names its [`ViewKey`]; [`Slot`]
//! keeps the last model that read well. The panes implement `ob_gui_api::Pane`. Nothing here names a window system or polls.

mod armada_card;
mod armada_pane;
mod armada_panels;
mod armada_summary;
mod audit;
mod bound;
mod call;
mod changelog;
mod chart;
mod check_icon;
mod checks_pane;
mod checks_screen;
mod checks_trends;
mod config;
mod cost_words;
mod epic_graph;
mod fetch;
mod findings_pane;
mod finish;
mod finished;
mod finished_sections;
mod finished_turns;
mod graph_view;
mod held;
mod key;
mod level_fields;
mod lines;
mod lists;
mod matches;
mod perf_cards;
mod perf_checks;
mod perf_controls;
mod perf_dashboard;
mod perf_flow;
mod perf_fmt;
mod perf_history;
mod perf_machine;
mod perf_narrow;
mod perf_overbridge;
mod perf_pane;
mod perf_procs;
mod perf_runs;
mod perf_sessions;
mod perf_trends;
mod perf_usage;
mod plan_approval;
mod proposal_notes;
mod proposals_pane;
mod prs;
mod requests;
mod requests_pane;
mod reviews;
mod settings_buttons;
mod settings_pages;
mod settings_pane;
mod settings_repos;
mod slot;
mod stats;
mod steps;
mod table;
mod ticket_reader;
mod top;
mod top_pane;
mod turns;
mod turns_pane;
mod usage_chips;
mod welcome;
mod welcome_automation;
mod welcome_profile;
mod welcome_review;
mod work_decor;
mod work_detail;
mod work_graph;
mod work_groups;
mod work_held;
mod work_kanban;
mod work_people;
mod work_picks;
mod work_relations;
mod work_start;
mod work_table;
mod worklist;

pub use armada_pane::{
    ArmadaDetail, ArmadaEntry, ArmadaPane, ArmadaRow, ArmadaSection, ArmadaStanding,
    HIGHEST_PRIORITY, LOWEST_PRIORITY,
};
pub use armada_panels::ArmadaPanel;
pub use armada_summary::{SummaryLine, SummaryPrLine, SummaryView};
pub use audit::{AuditFilters, AuditPane};
pub use bound::Chorded;
pub use call::{
    ActionCall, ItemStart, PendingLines, Verdict, add_repo_call, admin_start_call, agent_stop_call,
    app_call, armada_pause_call, armada_retry_call, armada_rm_call, artifact_link_call, block_call,
    check_kill_call, check_move_call, cleanup_call, finding_decide_call, finished_restart_call,
    fix_main_call, guess_decide_call, icebox_call, inbox_retry_call, item_start, kill_call,
    level_mapping_call, local_review_clear_call, new_call, proposal_decide_call, relaunch_call,
    review_approve_call, review_ask_call, review_dismiss_call, review_draft_call, review_send_call,
    review_summary_call, review_toggle_call, rm_backup_call, rm_call, send_call, ship_request_call,
    silence_on_call, silence_toggle_call, start_call, thaw_call, thaw_prompt_call, with_notes,
};
pub use changelog::{ChangelogNote, ChangelogPane, ChangelogSeen, ChangelogSide};
pub use chart::{Bucket, Graph, Level, Marks, Point, Reading, Series, Tick};
pub use check_icon::{CheckIcon, CheckKind, CheckScope};
pub use checks_pane::ChecksPane;
pub use checks_screen::{CheckAct, CheckHead, CheckLine, CheckTile, ChecksScreen, RowActs};
pub use checks_trends::LegendEntry;
pub use config::{GuiViewsSection, std_duration};
pub use fetch::{Fetch, FetchError, LoadError, load};
pub use findings_pane::{FINDING_COLUMNS, FindingAt, FindingsPane};
pub use finish::FinishAs;
pub use finished::{
    FinishedPane, LinkTarget, child_of_row, day_group, found_elsewhere, link_target, row_age,
    row_facts, step_state, total_rows,
};
pub use finished_sections::{
    FinishedSection, ci_line, cost_rows, decided_by, left_line, left_lines, local_checks,
    outcome_by, outcome_word, shipped_size, shipped_text,
};
pub use finished_turns::{OpenTurn, TurnAct, TurnLog, TurnLogRow};
pub use graph_view::{GraphView, wheel_factor};
pub use held::{Bar, Brief, HeldPane, Listed, Picked, Spot, Submission};
pub use key::{PerfWindow, PrKind, ViewKey, plain};
pub use level_fields::{LEVEL_FIELDS, LevelField, mapping_of};
pub use lines::{Mark, Span, ViewLine};
pub use lists::{Goto, Homes, PrsPane, WorkView, WorklistPane};
pub use matches::{GuessLine, JoinedLine, LEVELS, LevelLine, LevelText, Matches};
pub use ob_prlist::PrAction;
pub use ob_proto::gui::WorklistScope;
pub use perf_checks::{PerfChecks, PickedCheck};
pub use perf_dashboard::{DashItem, DashSection, Dashboard, Opens, Tile, dashboard};
pub use perf_flow::{FLOW_AT, FlowPanel};
pub use perf_machine::{MachineFigure, MachinePanel};
pub use perf_narrow::{Toolbar, chip_label};
pub use perf_pane::{FINDINGS, GROUPS, PerfPane, PerfView, ViewRow};
pub use perf_procs::{cpu_text, memory_text};
pub use perf_sessions::SessionsBy;
pub use perf_trends::{ReachPanel, TrendRow};
pub use perf_usage::LimitRow;
pub use plan_approval::{PlanAnswer, PlanApprovals};
pub use proposal_notes::DiffPlace;
pub use proposals_pane::{EditTarget, ProposalShown, ProposalSubject, ProposalsPane};
pub use prs::{
    Entry, Layer, RowAct, Section, Stage, actions_of, listing, offers, refresh_outcome, sections,
    stacks, stage_of, start_workspace,
};
pub use requests::PromptReply;
pub use requests::{Choice, Command, Inbox, Refusal, Seen};
pub use requests_pane::{PaneButton, RequestScope, RequestSections, RequestsPane};
pub use reviews::{
    Bucket as ReviewBucket, PrCard, ReviewSection, ReviewTarget, RowChoice, Sort as ReviewSort,
    Standing,
};
pub use settings_buttons::{ButtonItem, ButtonMoves, ButtonSide};
pub use settings_pages::{
    AGENTS_PAGE, Control, OTHER_PAGE, Page, REPOS_PAGE, SETTINGS_GROUPS, SETTINGS_PAGES, Setting,
    SettingChoice,
};
pub use settings_pane::{
    AddRepo, DocLine, HookCommand, ModItem, Origin, RepoValue, ScopeChoice, SettingRow,
    SettingsPane, StateOverride, StatePart, patterns_of, with_patterns,
};
pub use settings_repos::{Duplicate, RepoAct, RepoRow};
pub use slot::{Slot, compat_notice};
pub use stats::{StatLine, Which, idle, meter, percent, reasons, table};
pub use steps::step_list;
pub use table::{Cell, Column, Kind, Row as TableRow, Sort as TableSort, Table, TableState, Value};
pub use ticket_reader::{
    Above, Block, FactLine, Read as TicketRead, TicketReader, TicketRef, safe_markdown,
};
pub use top::{
    Action, ButtonLine, Line, Request, Subject, Tone, buttons, forced_refresh_request, header,
    lines, refresh_request, tone_of,
};
pub use top::{header_job, main_job};
pub use top_pane::{ButtonView, Intent, LineView, TopPane, TopView};
pub use turns::{OpenDiff, Row as TurnRow, Shut, open_diff, tree};
pub use turns_pane::{DiffTarget, Selected, TurnsIntent, TurnsPane};
pub use usage_chips::{
    Heat, Measure, ProcessLine, UsageChip, UsageDetail, UsageGraph, usage_chips, usage_detail,
};
pub use welcome::{WelcomeFlow, WelcomePage};
pub use welcome_automation::{
    AutomationKey, AutomationPicks, AutomationRow, AutomationView, automation_changes,
    automation_view,
};
pub use welcome_profile::{
    ProfileChoice, ProfileLine, ProfileView, RiskProfile, profile_changes, profile_view,
};
pub use welcome_review::{ReviewLine, ReviewPicks, review_changes, review_view};
pub use work_detail::{DetailLine, WorkDetail};
pub use work_graph::{EdgeKind, GraphEdge, GraphFrame, GraphNode, WorkGraph};
pub use work_groups::{GroupHead, Grouping};
pub use work_held::{HeldWorkspaceList, HeldWorkspaceRow};
pub use work_kanban::{KanbanBoard, KanbanCard, KanbanColumn};
pub use work_picks::{LoopControl, MOST_AT_ONCE, Pick, Picks};
pub use work_start::StartButton;
pub use work_table::{TableHead, WorkLine, WorkTable};
pub use worklist::{
    Chip, ChipState, Query, Ready, Row, Sort, chip_states, epic_text, has_epic, ready_of, row_key,
    rows, selected_after, ticket_rows,
};
