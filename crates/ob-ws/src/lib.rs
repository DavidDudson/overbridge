//! Building blocks the workspace lifecycle commands share: the handoff file (`src/handoff.ts`), the repo hooks
//! (`src/hooks.ts`) and the work item id a branch names (`itemIdOf` in `src/pm/index.ts`).

mod handoff;
mod hooks;
mod item;

pub use handoff::{Handoff, Reason, Row, THAW_PROMPT, render, stamp, thaw_first_message, write};
pub use hooks::{Hook, HookContext, Report, Sinks, Site, repo_config, run};
pub use item::item_id_of;
