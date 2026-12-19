//! Key bindings of the list panes (Tickets and Pull Requests): what a pane does with a key it does not bind itself.
//!
//! Pure. A pane loads the root config's `bindings` block, runs a binding itself and draws what a step says.

mod controller;
mod logic;
mod prompt;
mod types;

pub use controller::{Controller, Step};
pub use logic::{
    BINDING_TIMEOUT_MS, BindingTarget, ClaimedBranch, Outcome, binding_env, binding_legend,
    branch_names_item, pr_target, run_outcome, send_target_of, send_text_of, ticket_target,
    workspace_for_item,
};
pub use prompt::{Prompt, PromptStep, prompt_chunk, prompt_line};
pub use types::{BindingPane, KeyBinding, binding_for, is_binding_key, pane_bindings};
