//! Building blocks the workspace lifecycle commands share: the handoff file (`src/handoff.ts`), the repo hooks
//! (`src/hooks.ts`) and the work item id a branch names (`itemIdOf` in `src/pm/index.ts`).

mod handoff;
mod hooks;
mod item;
mod keep;
mod launch;
mod verify;

pub use handoff::{Handoff, Reason, Row, THAW_PROMPT, render, stamp, thaw_first_message, write};
pub use hooks::{Hook, HookContext, Report, Sinks, Site, repo_config, run};
pub use item::item_id_of;
pub use keep::{
    Conversation, Plan, REOPEN_COOLDOWN_MS, Reopen, agent_command, ensure_agent_pane, find_pane,
    pane_title, placement, plan_reopen,
};
pub use launch::{
    CHROME_ARG, CODE_MODE_ENV, DEFAULT_MODEL, EnvFault, LaunchFlags, code_mode_default,
    env_name_fault, is_empty_launch, launch_from_flags, launch_model, launch_of, layer_launch,
    merge_launch, model_fault, only_model_changed, only_shorthands, parse_env_pairs,
    uses_claude_only, with_model,
};
pub use verify::{
    AGENT_STABLE_MS, AGENT_UP_MS, NotStarted, Recovery, Watch, agent_came_up, require_agent,
};
