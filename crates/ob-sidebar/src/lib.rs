//! The terminal sidebar's pure core.
//!
//! `entry` is what the rules read of a card, `lane` puts a card in its group, `sort` and `focus` order and trim the list, and `scroll` fits it to the pane.

mod agent;
mod assemble;
mod cache;
mod card;
mod cleanmark;
mod decor;
mod entries;
mod entry;
mod finished;
mod focus;
mod fold;
mod footer;
mod frame;
mod gather;
mod help;
mod help_keys;
mod hints;
mod input;
mod lane;
mod limits;
mod links;
mod look;
mod meters;
mod motion;
mod num;
mod order;
mod pane;
mod plan;
mod poll;
mod progress;
mod prompt;
mod read;
mod reap;
mod screen;
mod scroll;
mod sidecars;
mod sort;
mod statefile;
mod staterec;
mod text;
mod topcache;
mod views;

pub use agent::{AgentDetail, AgentWorld, CardInputs, entry_for, glyph_for, parse_agent_detail};
pub use assemble::{CardFacts, CardSource, TopCache, guarded_entry, review_note, workspace_entry};
pub use cache::{STALE_CACHE_MS, cache_is_stale, card_label, fault_entry};
pub use card::{
    CardView, Expanded, ToolCall, entry_height, entry_heights, entry_lines, header_at, header_for,
    starts_lane,
};
pub use cleanmark::{
    HeadTarget, LocalReview, MarkRepo, head_target, mark_live, mark_text, parse_local_review,
    ref_sha,
};
pub use decor::{
    Claim, DecorRecord, DecorRow, InputRepo, InputRow, decor_error, decor_input, with_decor,
};
pub use entries::{EntrySource, OrchestrationTab, entries, orchestration_card, with_receipt};
pub use entry::{
    Badge, BarCell, Checks, Counts, Decor, Entry, Finish, Marks, PrRef, Progress, Section, Stack,
};
pub use finished::{Finished, finished_rows};
pub use focus::{Arranged, arrange_entries, focus_entries};
pub use fold::{Folded, fold_entries};
pub use footer::{BusyVerb, Footer, Prompt, footer_rows};
pub use frame::{Frame, render_sidebar, workspaces_title};
pub use gather::{Decorated, Extras, Judge, Model, Readers, Source, StateRead, gather};
pub use help::{
    HelpEntry, HelpGroup, border_label, help_lines, panel_rows, render_help, scroll_help,
};
pub use help_keys::{BoundKeys, HelpOptions, help_groups};
pub use hints::{
    HeldCounts, IdleFacts, ReviewRecord, icebox_hint, idle_days_for, parse_held, review_line,
};
pub use input::{
    HelpStep, Input, ListLayout, Step, Travel, commit_digit, entry_at, help_key_step,
    hits_help_hint, step_for, target_for,
};
pub use lane::{Lane, group_key, lane_of, wants_you};
pub use limits::{Hours, limit_rows};
pub use links::{Link, LinkPr, QueueView, Ticket, checks_of, prs_of, stacks_of};
pub use look::{BadgeIcon, Receipt, TabBadge, badge_text, gauge_text, receipt_text};
pub use meters::{receipt_of, tooling_running};
pub use motion::{Motion, Pace, animate};
pub use ob_state::{FinishFacts, Finisher, finish_of};
pub use ob_state::{Gauge, Headline, card_id, gauge_of, sidebar_label};
pub use ob_state::{Limit, Limits};
pub use ob_view::cache_shape::top_cache_fault;
pub use ob_view::reaper::{Reaped, read_reap_marks};
pub use order::{Record, workspace_order};
pub use pane::{ActionHost, BindingHost, Chunk, Pane, PaneHost, Scene, TabHost, ViewHost};
pub use plan::{KillStep, StartPlan, kill_step, parse_start};
pub use poll::{Facts, settle, stopped_tabs, with_counts, with_finish, with_waiting_glyph};
pub use progress::{cell_of, progress_of_card};
pub use prompt::{PromptStep, prompt_chunk, prompt_input};
pub use read::{parse_limits, recently_finished};
pub use reap::HostError;
pub use screen::{Faults, Paint, Screen, footer_to_draw};
pub use scroll::{body_rows_for, clamp_scroll, pinned_count, pinned_rows_for, scroll_for};
pub use sidecars::{asleep_workspaces, pending_proposals, stuck_workspaces};
pub use sort::{Grouping, SidebarSort, group_order, sort_entries};
pub use statefile::{StateDoc, try_read_state};
pub use staterec::workspace_fault;
pub use text::{
    BadgedRow, StatusLine, Tint, badged_row, bar_text, duration_text, state_text, status_for,
    wrap_text,
};
pub use topcache::{FileText, read_top_cache};
pub use views::{Layout, next_grouping, next_sort, offered_grouping, offered_sort};
