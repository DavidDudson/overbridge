//! The check queue and the check runs views of the @perf pane (a port of `src/checks.ts`): the rows and columns, the moves
//! that reorder the queue, and the frames drawn from them.

mod moves;
mod queue;
mod recent;
mod text;

pub use moves::{Move, moved_index, spread_keys};
pub use queue::{
    CheckRow, ChecksView, QueueEstimates, check_rows, is_queue_order, moved_overrides,
    queue_columns, queue_estimates, render_checks,
};
pub use recent::{
    ContextCall, RECENT_WINDOW_MS, RecentCheck, recent_columns, recent_key, recent_totals,
    render_recent,
};
pub use text::token_text;

/// Rows the frame takes beyond the list: top border, header, footer, bottom border.
pub const CHECKS_CHROME: usize = 4;
