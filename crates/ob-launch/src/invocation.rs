//! What starts a workspace's agent: its argv, folder and env (`agentInvocation`, `firstLaunch` and `agentSpawnSpec` of `src/commands.ts`).
//! Its tests replay `tests/golden/agent-invocation.json`, recorded from the TypeScript `agentInvocation` before the TypeScript supervisor was deleted.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use ob_config::load_root_layers;
use ob_devshell::{CaptureError, Deps, Invocation as ShellRun, Spec, Stop, System, invocation};
use ob_proto::gui::AgentSettings;
use ob_proto::state::AgentLaunch;
use ob_pty::policy::launch_args;
use ob_ws::{
    CODE_MODE_ENV, GitSite, LaunchRole, PreCommit, admin_prompt, agent_git_env, claude_trust,
    code_mode_default, is_empty_launch, layer_launch, layer_role, mcp_config, repo_config,
    resolve_settings, role_launch, scaffold_plugins, scratch_env,
};
use serde_json::{Value, json};

use crate::failure::Failure;
use crate::site::{
    Site, SiteFiles, agent_dir, can_resume, claude_config, current_launch, on_path, own_command,
    scaffold, trusted,
};
use crate::state::{agent_of, read_workspace, repo_names};

/// How long one of the git reads that decide whether the hooks folder is needed may run.
const GIT_READ_LIMIT: Duration = Duration::from_secs(30);

/// A process environment.
pub type Vars = BTreeMap<String, String>;

/// What to run for a workspace's agent: the command, the folder to run it in and the env to add to the caller's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentInvocation {
    pub cmd: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vars,
    /// The names in `env` that the launch settings set, so a restart can drop the ones they no longer do.
    pub launch_env: Vec<String>,
}

impl AgentInvocation {
    /// `agentSpawnSpec`: what a terminal the GUI hosts runs (`GET /ws/<ws>/spawn/agent`, schema `gui-spawn`).
    #[must_use]
    pub fn spawn_spec(&self) -> Value {
        json!({ "argv": self.cmd, "env": self.env, "cwd": self.cwd })
    }
}

/// Why an agent cannot be started.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct InvocationError(String);

impl InvocationError {
    /// The failure of a launch, worded for the caller.
    #[must_use]
    pub fn of(failure: Failure) -> Self {
        match failure {
            Failure::Message(text) => Self(text),
            Failure::Reported => Self("the command reported its own failure".to_owned()),
            Failure::Fallback => Self(
                "state.json or the root config has a shape the native launch cannot read"
                    .to_owned(),
            ),
        }
    }
}

/// The agent's argv for workspace `ws`: `--name <ws>` names the session after its workspace, so `ListAgents` and `SendMessage` reach it by that name.
fn workspace_claude_args(ws: &str, settings: &Path, mcp: &str, extra: &[String]) -> Vec<String> {
    let mut argv: Vec<String> = [
        "claude",
        "--settings",
        &settings.display().to_string(),
        "--mcp-config",
        mcp,
        "--name",
        ws,
    ]
    .iter()
    .map(|word| (*word).to_owned())
    .collect();
    argv.extend(extra.iter().cloned());

    argv
}

/// The root config's `agent-roles` entry for `role` as the flags it makes; none when the role sets neither model nor effort.
pub(crate) fn role_of(root: &Value, role: &str) -> Option<AgentLaunch> {
    let entry = root.pointer(&format!("/agentRoles/{role}"))?;
    let field = |key: &str| entry.get(key).and_then(Value::as_str);
    let launch = role_launch(field("model"), field("effort"));

    (!is_empty_launch(&launch)).then_some(launch)
}

/// The role flags a workspace's Claude starts with: `implementer`, under `check-wake` for an agent started by a finished check.
fn workspace_role(root: &Value, role: LaunchRole) -> Option<AgentLaunch> {
    let implementer = role_of(root, "implementer");
    let wake = match role {
        LaunchRole::Implementer => None,
        LaunchRole::CheckWake => role_of(root, "check-wake"),
    };

    match (implementer, wake) {
        (Some(base), Some(over)) => Some(layer_role(&base, &over)),
        (base, over) => over.or(base),
    }
}

/// The root config's `agent-launch` for `agent`, under the workspace's own launch settings (`agentLaunchOf`).
fn launch_of_workspace(
    site: &Site<'_>,
    record: &serde_json::Map<String, Value>,
    agent: &str,
    role: LaunchRole,
) -> Result<AgentLaunch, Failure> {
    let layers = load_root_layers(&site.env.root.join("config.yml"))
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let root: Option<AgentLaunch> = layers
        .to_json()
        .pointer(&format!("/agentLaunch/{agent}"))
        .and_then(|found| serde_json::from_value(found.clone()).ok());

    let own = layer_launch(root.as_ref(), Some(&current_launch(record)?));

    let role = (agent == "claude")
        .then(|| workspace_role(layers.to_json(), role))
        .flatten();

    Ok(role.map_or_else(|| own.clone(), |role| layer_role(&role, &own)))
}

/// What `ws`'s agent starts on and where each setting comes from; none for an agent that takes no model or effort.
///
/// # Errors
/// An unreadable config, state or workspace.
pub fn agent_settings(env: &ob_cli::Env, ws: &str) -> Result<Option<AgentSettings>, Failure> {
    let record = read_workspace(env, ws)?;

    if agent_of(&record)? != "claude" {
        return Ok(None);
    }
    let parsed = load_root_layers(&env.root.join("config.yml"))
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let layers = parsed.to_json();
    let root: Option<AgentLaunch> = layers
        .pointer("/agentLaunch/claude")
        .and_then(|found| serde_json::from_value(found.clone()).ok());
    let own = current_launch(&record)?;
    let role = workspace_role(layers, LaunchRole::Implementer);

    Ok(Some(resolve_settings(&own, root.as_ref(), role.as_ref())))
}

/// The `--mcp-config` JSON: the tool server is `ob mcp`, from `OVERBRIDGE_OB` or `PATH`; an agent with none is told so.
pub fn mcp_json(site: &mut Site<'_>) -> String {
    mcp_json_with(site, false)
}

/// [`mcp_json`] for a workspace: with the browser panel's `DevTools` server when the root config's `guard.browser-mcp` is on.
fn workspace_mcp_json(site: &mut Site<'_>) -> String {
    let layers = load_root_layers(&site.env.root.join("config.yml")).ok();
    let browser = layers
        .as_ref()
        .and_then(|found| found.to_json().pointer("/guard/browserMcp"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    mcp_json_with(site, browser)
}

fn mcp_json_with(site: &mut Site<'_>, browser: bool) -> String {
    let bin = (site.var)("OVERBRIDGE_OB")
        .filter(|text| !text.is_empty())
        .or_else(|| on_path("ob", site.var).map(|path| path.display().to_string()));

    if bin.is_none() {
        drop(writeln!(
            site.err,
            "WARNING: no overbridge tool server: ob is not installed (set OVERBRIDGE_OB or put ob on PATH). This agent has no mcp__overbridge__* tools."
        ));
    }

    mcp_config(bin.as_deref(), browser)
}

/// Record the workspace folder, and the folder the agent starts in when it is another, as trusted.
fn trust(site: &mut Site<'_>, folder: &Path, start: &Path) -> Result<(), Failure> {
    let root = site.env.root.clone();
    let config = claude_config(site.var);

    trusted(&mut *site.err, |warn| {
        claude_trust(&config, &root, folder, warn)
    })?;

    if start != folder {
        trusted(&mut *site.err, |warn| {
            claude_trust(&config, &root, start, warn)
        })?;
    }

    Ok(())
}

const fn no_warning(_text: &str) {}

/// The lookups a dev shell makes, over the real shell, disk and `PATH` with the env and cache folder the caller gave.
struct ShellDeps<'deps> {
    var: &'deps dyn Fn(&str) -> Option<String>,
    base: &'deps Vars,
    warned: &'deps RefCell<Vec<String>>,
}

impl ShellDeps<'_> {
    const fn system() -> System {
        System { warn: no_warning }
    }
}

impl Deps for ShellDeps<'_> {
    fn capture(&self, command: &str, dir: &Path) -> Result<String, CaptureError> {
        Self::system().capture(command, dir)
    }

    fn read(&self, file: &Path) -> Option<String> {
        Self::system().read(file)
    }

    fn store(&self, file: &Path, text: &str) -> std::io::Result<()> {
        Self::system().store(file, text)
    }

    fn cache_dir(&self) -> PathBuf {
        let set = |name: &str| (self.var)(name).filter(|text| !text.is_empty());
        let base = set("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| set("HOME").map(|home| PathBuf::from(home).join(".cache")))
            .unwrap_or_default();

        base.join("overbridge").join("shell")
    }

    fn base(&self) -> HashMap<String, String> {
        self.base.clone().into_iter().collect()
    }

    fn has(&self, command: &str) -> bool {
        Self::system().has(command)
    }

    fn warn(&self, msg: &str) {
        self.warned.borrow_mut().push(msg.to_owned());
    }
}

/// One `git -C <dir> <args>` with exactly `env`: its trimmed stdout, or none when git fails.
fn git_in(env: &Vars, dir: &Path, args: &[&str]) -> Option<String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args).env_clear().envs(env);

    ob_spawn::capture(&mut command, GIT_READ_LIMIT)
        .ok()
        .filter(|found| found.success)
        .map(|found| found.stdout)
}

/// Each repo's folder and loaded config; a repo whose config fails to load is left out, so its hooks run as written.
fn loaded_repo_configs(root: &Path, ws: &str, repos: &[String]) -> Vec<(PathBuf, Value)> {
    repos
        .iter()
        .filter_map(|repo| {
            let dir = root.join(ws).join(repo);

            repo_config(root, &dir, repo)
                .ok()
                .map(|config| (dir, config))
        })
        .collect()
}

fn io_failure(fault: &std::io::Error) -> Failure {
    Failure::say(fault.to_string())
}

/// The shell the agent starts in, recorded for `add`, which warns when another repo's tools would leak into it.
fn record_shell(site: &Site<'_>, ws: &str, inside: Option<&str>) -> Result<(), Failure> {
    let file = site.env.meta().join("agent").join(format!("{ws}.shell"));

    let Some(repo) = inside else {
        drop(std::fs::remove_file(&file));

        return Ok(());
    };

    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|fault| io_failure(&fault))?;
    }

    std::fs::write(&file, repo).map_err(|fault| io_failure(&fault))
}

/// The launch layers' arguments, then the caller's, then an admin workspace's prompt.
fn agent_flags(
    record: &serde_json::Map<String, Value>,
    launch: &AgentLaunch,
    extra: &[String],
) -> Vec<String> {
    let mut flags = launch.args.clone();
    flags.extend(extra.iter().cloned());

    if record.get("admin").is_some_and(|mark| !mark.is_null()) {
        flags.push("--append-system-prompt".to_owned());
        flags.push(admin_prompt().to_owned());
    }

    flags
}

/// The settings a Claude started in `start` loads with `--settings`: the plugin ones when it starts in the workspace folder, else the
/// workspace's own copy, because Claude reads `.claude/settings.json` only from its own folder.
fn settings_file(
    site: &Site<'_>,
    ws: &str,
    start: &Path,
    warned: &RefCell<Vec<String>>,
) -> Result<PathBuf, Failure> {
    if start != site.env.root.join(ws) {
        return Ok(site
            .env
            .meta()
            .join("workspaces")
            .join(format!("{ws}.settings.json")));
    }
    let files = SiteFiles::of(site.var);
    let site = files.site(&site.env.root, start);

    scaffold_plugins(&site, &|text| warned.borrow_mut().push(text.to_owned()))
        .map_err(|fault| Failure::say(fault.to_string()))
}

/// Builds the invocation for both entry points. It writes the scaffold, trust and dev-shell record files before it assembles the env.
///
/// # Errors
///
/// A [`Failure`] saying why it could not be done.
pub fn invoke(
    site: &mut Site<'_>,
    ws: &str,
    role: LaunchRole,
    extra: &[String],
    process_env: &Vars,
) -> Result<AgentInvocation, Failure> {
    let record = read_workspace(site.env, ws)?;
    let repos = repo_names(&record)?;
    let agent = agent_of(&record)?;
    if agent == "agy" {
        return Err(Failure::say(format!(
            "{ws} was made for agy, which overbridge no longer runs; remove it with `overbridge rm {ws}`"
        )));
    }
    let launch = launch_of_workspace(site, &record, &agent, role)?;

    scaffold(site, ws)?;
    let root = site.env.root.clone();
    let folder = root.join(ws);
    let start = PathBuf::from(agent_dir(site.env, site.var, ws, &repos));

    trust(site, &folder, &start)?;
    let only = match repos.as_slice() {
        [only] => Some(only.as_str()),
        _ => None,
    };
    let spec = match only {
        Some(repo) => repo_config(&root, &folder.join(repo), repo)
            .map_err(|fault| Failure::say(fault.to_string()))
            .map(|config| Spec::from_config(&config))?,
        None => None,
    };
    let warned = RefCell::new(Vec::new());
    let flags = agent_flags(&record, &launch, extra);
    let settings = settings_file(site, ws, &start, &warned)?;
    let argv = workspace_claude_args(ws, &settings, &workspace_mcp_json(site), &flags);
    let plain = ShellRun {
        cmd: argv,
        cwd: start,
        env: Vec::new(),
        stdout: None,
    };
    let (shell_repo, shell_dir) = repos.first().map_or_else(
        || (String::new(), folder.clone()),
        |first| (first.clone(), folder.join(first)),
    );
    let deps = ShellDeps {
        var: site.var,
        base: process_env,
        warned: &warned,
    };
    let run = invocation(&shell_repo, &shell_dir, spec.as_ref(), plain, &deps)
        .map_err(|Stop::Refuse(text)| Failure::say(text))?;

    for line in warned.take() {
        drop(writeln!(site.err, "{line}"));
    }
    record_shell(site, ws, only.filter(|_repo| spec.is_some()))?;
    let mut env = Vars::new();

    let (name, value) = code_mode_default(process_env.get(CODE_MODE_ENV).map(String::as_str));
    env.insert(name, value);
    env.extend(run.env);
    let launch_env = launch.env.keys().cloned().collect();
    env.extend(launch.env);
    let seen: Vars = process_env
        .iter()
        .chain(env.iter())
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let configs = loaded_repo_configs(&root, ws, &repos);
    let hooks: Vec<PreCommit<'_>> = configs
        .iter()
        .map(|(dir, config)| PreCommit {
            dir,
            skip: config
                .pointer("/preCommit/skip")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            run: config.pointer("/preCommit/run").and_then(Value::as_str),
        })
        .collect();
    let own = own_command(site.var);
    let site = GitSite {
        root: &root,
        ws,
        own: &own,
    };

    env.extend(agent_git_env(&site, &seen, &hooks, &git_in).map_err(|fault| io_failure(&fault))?);
    env.insert("OVERBRIDGE_NAME".to_owned(), ws.to_owned());
    env.insert("OVERBRIDGE_ROOT".to_owned(), root.display().to_string());
    env.extend(scratch_env(&root, ws).map_err(|fault| io_failure(&fault))?);

    Ok(AgentInvocation {
        cmd: run.cmd,
        cwd: run.cwd,
        env,
        launch_env,
    })
}

/// The agent's first launch (`firstLaunch`): `--continue` stays only when the agent has a conversation to resume.
///
/// # Errors
/// As [`invoke`].
pub fn first_launch_in(
    site: &mut Site<'_>,
    ws: &str,
    extra: &[String],
    process_env: &Vars,
) -> Result<AgentInvocation, InvocationError> {
    let resume = read_workspace(site.env, ws)
        .and_then(|record| repo_names(&record))
        .map(|repos| can_resume(site.env, site.var, ws, &repos))
        .map_err(InvocationError::of)?;

    invoke(
        site,
        ws,
        LaunchRole::Implementer,
        &launch_args(extra, resume, extra),
        process_env,
    )
    .map_err(InvocationError::of)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const BOTH: &str = r#"{"agentRoles":{"implementer":{"model":"i","effort":"high"},"check-wake":{"model":"w","effort":"low"}}}"#;

    #[rstest]
    #[case::implementer_ignores_check_wake(BOTH, LaunchRole::Implementer, &[], &["--model", "i", "--effort", "high"])]
    #[case::check_wake(BOTH, LaunchRole::CheckWake, &[], &["--model", "w", "--effort", "low"])]
    #[case::unset_field_falls_back(
        r#"{"agentRoles":{"implementer":{"model":"i","effort":"high"},"check-wake":{"effort":"low"}}}"#,
        LaunchRole::CheckWake,
        &[],
        &["--model", "i", "--effort", "low"]
    )]
    #[case::unset_role_changes_nothing(
        r#"{"agentRoles":{"implementer":{"model":"i"}}}"#,
        LaunchRole::CheckWake,
        &[],
        &["--model", "i"]
    )]
    #[case::check_wake_alone(
        r#"{"agentRoles":{"check-wake":{"model":"w"}}}"#,
        LaunchRole::CheckWake,
        &[],
        &["--model", "w"]
    )]
    #[case::workspace_wins(BOTH, LaunchRole::CheckWake, &["--model", "mine"], &["--effort", "low", "--model", "mine"])]
    fn a_workspace_agent_starts_with_its_role(
        #[case] root: &str,
        #[case] role: LaunchRole,
        #[case] own: &[&str],
        #[case] want: &[&str],
    ) -> Result<(), serde_json::Error> {
        let root: Value = serde_json::from_str(root)?;
        let own = own.iter().map(|word| (*word).to_owned()).collect();
        let own = ob_ws::launch_of(BTreeMap::new(), own);
        let got = workspace_role(&root, role).map(|found| layer_role(&found, &own).args);

        assert_eq!(got.unwrap_or_default(), want);

        Ok(())
    }
}
