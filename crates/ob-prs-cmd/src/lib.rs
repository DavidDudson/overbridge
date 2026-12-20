//! overbridge prs: the Pull Requests tab's rows and the stacks folded in them. Pure: no clock, no terminal, no files.

mod anim;
mod checklist;
mod host;
mod keys;
mod pane;
mod parts;
mod prs_view;
mod reviews;
mod row;
mod sort;
mod stacks;
mod stage;
mod time;
mod ui;

pub use checklist::{
    Checklist, ChecklistStage, Effect, Held, HeldFinding, ReviewEvent, Severity, Step,
    open_checklist, render_checklist, step_checklist,
};
pub use host::{
    Actions, Bound, Cache, Decorate, Decorated, Facts, Failure, Feedback, Host, Job, Refresher,
    Reviews, Source,
};
pub use keys::{
    Cursor, KeyStep, Nav, Pair, Pending, Table, WatchStep, action_for_key, key_step, move_across,
    split_height, watch_key_step,
};
pub use pane::{PrPane, REFRESH_MS};
pub use prs_view::{
    Line, PRS_CHROME, animated, detail_line, legend_for, line_count, lines_of, order, render,
    scroll, scroll_lines,
};
pub use reviews::{
    CHROME as REVIEWS_CHROME, Group, State as ReviewsState, animated as reviews_animated,
    line_count as reviews_line_count, lines_of as reviews_lines_of, order as reviews_order,
    render as reviews_render, scroll as reviews_scroll, split as reviews_split,
};
pub use row::{Bot, PrRow, ReviewEnv, StackMark};
pub use sort::{SortMode, natural_cmp, sort_pr_rows};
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
