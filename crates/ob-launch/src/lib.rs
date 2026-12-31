//! What starts a workspace's agent: its argv, folder and env, and the spec the GUI's terminal runs.
//!
//! It sits below the daemon so `obd` builds a spec in its own process; `ob-life` runs the same code for the commands that start an agent.

mod chosen;
mod failure;
mod invocation;
mod locked;
mod orchestration;
mod planning;
mod site;
mod spawn_spec;
mod state;
mod supervised;

pub use chosen::{Chosen, change_orchestrator, chosen_orchestrator};
pub use failure::Failure;
pub use invocation::{
    AgentInvocation, InvocationError, Vars, agent_settings, first_launch_in, invoke, mcp_json,
};
pub use locked::locked;
pub use orchestration::{
    OrchestrationLaunch, first_launch_of, first_session_args, launch_of, process_env,
};
pub use site::{
    Site, SiteFiles, agent_dir, can_resume, claude_config, current_launch, has_transcript,
    non_empty, on_path, own_command, package_dir, scaffold, transcript_dir, trusted,
};
pub use spawn_spec::{chat_spec, is_orchestration_session, spawn_spec};
pub use state::{
    Record, agent_of, describe, js_key_order, read_state_value, read_workspace, repo_names,
    workspaces_of,
};
pub use supervised::{
    EXTRA_MARKER, Supervised, SupervisedStart, split_marker, supervised, supervised_start,
};
