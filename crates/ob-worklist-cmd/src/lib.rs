//! overbridge worklist: the Tickets pane over the model of `ob-worklist` (a port of `src/worklist-run.ts`).

mod keys;
mod render;

pub use keys::{Effect, Tickets, pick_repo, repo_prompt};
pub use render::{ListView, render_detail, render_list};
