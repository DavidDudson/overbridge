//! overbridge prs: the Pull Requests tab's rows and the stacks folded in them. Pure: no clock, no terminal, no files.

mod prs_view;
mod row;
mod stacks;
mod stage;
mod time;
mod ui;

pub use prs_view::{
    Line, PRS_CHROME, animated, detail_line, legend_for, line_count, lines_of, order, render,
    scroll, scroll_lines,
};
pub use row::{Bot, PrRow, StackMark};
pub use stacks::{
    fold_stacks, own_row, own_rows, prs_in, stack_key_of, stack_prefix, summary_of, toggle_stack,
    with_layers, without_layers,
};
pub use stage::{
    PrAction, STAGES, Stage, StageLook, actions_of, mergeability, needs_me, next_of, sections_of,
    stage_of,
};
pub use time::{age, parse_iso_ms};
pub use ui::{ViewState, Watch, WatchEntry, WatchMark, WsCell};
