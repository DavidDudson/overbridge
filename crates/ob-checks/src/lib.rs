//! The check queue and check runs views of the @perf pane: rows, columns, the moves that reorder the queue, and the frames.

mod calls;
mod commands;
mod controller;
mod data;
mod filter;
pub mod gui;
mod moves;
mod queue;
mod queue_model;
mod recent;
mod targets;
mod text;
mod trends;
mod ws;

pub use calls::{call_columns, call_key, call_totals, render_calls};
pub use controller::{CALLS_WINDOW_MS, ChecksMode, Controller};
pub use data::{
    Disk, MoveError, PerWorkspace, QueueData, SHOWN_RUNS, Source, WsHistory, merged_calls,
    merged_runs, move_refusal,
};
pub use filter::{criteria, filter_checks};
pub use moves::{Move, moved_index, spread_keys};
pub use ob_checkq::ticket::Ticket;
pub use ob_history::calls::Call;
pub use ob_history::filter::Criteria;
pub use ob_history::views::Tool;
pub use ob_table::{CALL_KINDS, CHECK_KINDS, CallFilter, FilterKind};
pub use queue::{
    CheckRow, ChecksView, QueueEstimates, check_rows, is_queue_order, moved_overrides,
    queue_columns, queue_estimates, render_checks,
};
pub use queue_model::{LiveQueue, live_queue, moved_by_id, queue_model, ticket_pids};
pub use recent::{
    ContextCall, RECENT_WINDOW_MS, RecentCheck, recent_columns, recent_key, recent_totals,
    render_recent,
};
pub use text::token_text;
pub use ws::{latest_runs, ws_model};

/// Rows the frame takes beyond the list: top border, header, footer, bottom border.
pub const CHECKS_CHROME: usize = 4;
