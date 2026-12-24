//! Building blocks the workspace lifecycle commands share: the handoff file (`src/handoff.ts`), the repo hooks
//! (`src/hooks.ts`) and the work item id a branch names (`itemIdOf` in `src/pm/index.ts`).

mod admin;
mod agent_settings;
mod agent_state;
mod brief;
mod claude_trust;
mod file_links;
mod git_env;
mod git_hook;
mod git_hook_main;
mod handoff;
mod hooks;
mod item;
mod keep;
mod launch;
mod local_work;
mod plugins;
mod precommit;
mod problems;
mod scaffold;
mod verify;

pub use admin::{admin_name, admin_prompt};
pub use agent_settings::{
    HookSettings, OrchestrationSettings, PLANS_DIR, WorkspaceSettings, agent_state_hooks,
    mcp_config, orchestration_settings, plugins_settings_file, workspace_settings,
};
pub use agent_state::{
    AgentDetail, agent_detail, agent_state, agent_state_path, at_rest, turn_over,
};
pub use brief::{
    Brief, GhRepo, ORCHESTRATOR_LAUNCH_PROMPT, dev_shell_section, orchestrator_prompt,
    parse_gh_repos, render_brief, repo_table, wording_from_root, zero_comments_section,
};
pub use claude_trust::{ClaudeTrustError, claude_trust, claude_untrust};
pub use file_links::{Ide, file_link_section};
pub use git_env::{Env, GitIn, GitSite, PreCommit, agent_git_env, scratch_env};
pub use git_hook_main::git_hook_main;
pub use handoff::{Handoff, Reason, Row, THAW_PROMPT, render, stamp, thaw_first_message, write};
pub use hooks::{Hook, HookContext, Report, Sinks, Site, repo_config, run};
pub use item::{is_jira_key, is_owner_repo, item_id_of, template_fits};
pub use keep::{
    Conversation, Plan, REOPEN_COOLDOWN_MS, Reopen, agent_command, ensure_agent_pane, find_pane,
    pane_title, placement, plan_reopen,
};
pub use launch::{
    CHROME_ARG, CODE_MODE_ENV, DEFAULT_MODEL, EnvFault, LaunchFlags, LaunchRole, ModelVerdict,
    ProbeRun, code_mode_default, effort_fault, env_name_fault, is_empty_launch, launch_effort,
    launch_fault, launch_from_flags, launch_model, launch_of, layer_launch, layer_role,
    merge_launch, model_fault, only_model_changed, only_shorthands, parse_env_pairs, probe_models,
    resolve_settings, role_launch, uses_claude_only, with_effort, with_model,
};
pub use local_work::{
    LocalClaim, LocalGit, Snapshot, SystemLocalGit, digest, local_claims, local_work, snapshots,
};
pub use ob_config::ConfigError;
pub use plugins::{
    BUNDLED_MODS_MARKETPLACE, MODS_MARKETPLACE, PluginSettings, PluginSources,
    bundled_mods_settings, mods_dir, mods_settings, plugin_settings, workspace_plugin_settings,
};
pub use precommit::{Git, pre_commit_replacement, with_base};
pub use problems::{
    KnownMarketplace, PluginProblems, bundled_mod_problems, hollow_plugin_problems,
    parse_known_marketplaces, plugin_problems, required_skill_problems, skill_dirs,
};
pub use scaffold::{
    ScaffoldError, ScaffoldSite, ScaffoldWorkspace, orchestrator_system_prompt, scaffold,
    scaffold_orchestration, scaffold_plugins,
};
pub use verify::{
    AGENT_STABLE_MS, AGENT_UP_MS, NotStarted, Recovery, Watch, agent_came_up, require_agent,
};
