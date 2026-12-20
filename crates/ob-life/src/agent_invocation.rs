//! What starts a workspace's agent: its argv, folder and env (`agentInvocation`, `firstLaunch` and `agentSpawnSpec` of `src/commands.ts`).
//! Its tests replay `tests/golden/agent-invocation.json`, recorded from the TypeScript `agentInvocation` before the TypeScript supervisor was deleted.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use ob_check::args::shell::{Deps, Invocation as ShellRun, Spec, System, invocation};
use ob_check::args::{CaptureError, Stop};
use ob_cli::Env;
use ob_config::load_root_layers;
use ob_proto::state::AgentLaunch;
use ob_pty::policy::launch_args;
use ob_ws::{
    CODE_MODE_ENV, GitSite, PreCommit, admin_prompt, agent_git_env, agy_args, agy_trust,
    claude_trust, code_mode_default, layer_launch, mcp_config, repo_config, scaffold_plugins,
    scratch_env,
};
use serde_json::{Value, json};

use crate::add::{SiteFiles, on_path, scaffold};
use crate::failure::Failure;
use crate::layout::{agent_dir, can_resume, own_command};
use crate::new::{agy_settings, claude_config, trusted};
use crate::relaunch::current_launch;
use crate::state::{agent_of, read_workspace, repo_names};
use crate::{Ctx, Io, ctx_of};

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
    pub(crate) fn of(failure: Failure) -> Self {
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

/// The root config's `agent-launch` for `agent`, under the workspace's own launch settings (`agentLaunchOf`).
fn launch_of_workspace(
    ctx: &Ctx<'_>,
    record: &serde_json::Map<String, Value>,
    agent: &str,
) -> Result<AgentLaunch, Failure> {
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"))
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let root: Option<AgentLaunch> = layers
        .to_json()
        .pointer(&format!("/agentLaunch/{agent}"))
        .and_then(|found| serde_json::from_value(found.clone()).ok());

    Ok(layer_launch(root.as_ref(), Some(&current_launch(record)?)))
}

/// The `--mcp-config` JSON: the tool server is `ob mcp`, from `OVERBRIDGE_OB` or `PATH`; an agent with none is told so.
pub(crate) fn mcp_json(ctx: &mut Ctx<'_>) -> String {
    mcp_json_with(ctx, false)
}

/// [`mcp_json`] for a workspace: with the browser panel's DevTools server when the root config's `guard.browser-mcp` is on.
fn workspace_mcp_json(ctx: &mut Ctx<'_>) -> String {
    let layers = load_root_layers(&ctx.env.root.join("config.yml")).ok();
    let browser = layers
        .as_ref()
        .and_then(|found| found.to_json().pointer("/guard/browserMcp"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    mcp_json_with(ctx, browser)
}

fn mcp_json_with(ctx: &mut Ctx<'_>, browser: bool) -> String {
    let bin = (ctx.var)("OVERBRIDGE_OB")
        .filter(|text| !text.is_empty())
        .or_else(|| on_path("ob", ctx.var).map(|path| path.display().to_string()));

    if bin.is_none() {
        drop(writeln!(
            ctx.err,
            "WARNING: no overbridge tool server: ob is not installed (set OVERBRIDGE_OB or put ob on PATH). This agent has no mcp__overbridge__* tools."
        ));
    }

    mcp_config(bin.as_deref(), browser)
}

/// Record the workspace folder, and the folder the agent starts in when it is another, as trusted.
fn trust(ctx: &mut Ctx<'_>, folder: &Path, start: &Path, agy: bool) -> Result<(), Failure> {
    let root = ctx.env.root.clone();
    let config = claude_config(ctx.var);

    trusted(ctx, |warn| claude_trust(&config, &root, folder, warn))?;

    if agy {
        let settings = agy_settings(ctx.var);

        trusted(ctx, |warn| agy_trust(&settings, &root, folder, warn))?;
    }

    if start != folder {
        trusted(ctx, |warn| claude_trust(&config, &root, start, warn))?;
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
fn record_shell(ctx: &Ctx<'_>, ws: &str, inside: Option<&str>) -> Result<(), Failure> {
    let file = ctx.env.meta().join("agent").join(format!("{ws}.shell"));

    let Some(repo) = inside else {
        drop(std::fs::remove_file(&file));

        return Ok(());
    };

    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|fault| io_failure(&fault))?;
    }

    std::fs::write(&file, repo).map_err(|fault| io_failure(&fault))
}

/// The launch layers' arguments, then the caller's, then an admin workspace's prompt (Claude only).
fn agent_flags(
    record: &serde_json::Map<String, Value>,
    launch: &AgentLaunch,
    extra: &[String],
    agy: bool,
) -> Vec<String> {
    let mut flags = launch.args.clone();
    flags.extend(extra.iter().cloned());

    if record.get("admin").is_some_and(|mark| !mark.is_null()) && !agy {
        flags.push("--append-system-prompt".to_owned());
        flags.push(admin_prompt().to_owned());
    }

    flags
}

/// The settings a Claude started in `start` loads with `--settings`: the plugin ones when it starts in the workspace folder, else the
/// workspace's own copy, because Claude reads `.claude/settings.json` only from its own folder.
fn settings_file(
    ctx: &Ctx<'_>,
    ws: &str,
    start: &Path,
    warned: &RefCell<Vec<String>>,
) -> Result<PathBuf, Failure> {
    if start != ctx.env.root.join(ws) {
        return Ok(ctx
            .env
            .meta()
            .join("workspaces")
            .join(format!("{ws}.settings.json")));
    }
    let files = SiteFiles::of(ctx);
    let site = files.site(&ctx.env.root, start);

    scaffold_plugins(&site, &|text| warned.borrow_mut().push(text.to_owned()))
        .map_err(|fault| Failure::say(fault.to_string()))
}

/// Builds the invocation for both entry points. It writes the scaffold, trust and dev-shell record files before it assembles the env.
pub(crate) fn invoke(
    ctx: &mut Ctx<'_>,
    ws: &str,
    extra: &[String],
    process_env: &Vars,
) -> Result<AgentInvocation, Failure> {
    let record = read_workspace(ctx, ws)?;
    let repos = repo_names(&record)?;
    let agent = agent_of(&record)?;
    let agy = agent == "agy";
    let launch = launch_of_workspace(ctx, &record, &agent)?;

    scaffold(ctx, ws)?;
    let root = ctx.env.root.clone();
    let folder = root.join(ws);
    let start = PathBuf::from(agent_dir(ctx, ws, &repos, &agent));

    trust(ctx, &folder, &start, agy)?;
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
    let flags = agent_flags(&record, &launch, extra, agy);
    let argv = if agy {
        agy_args(&flags)
    } else {
        let settings = settings_file(ctx, ws, &start, &warned)?;

        workspace_claude_args(ws, &settings, &workspace_mcp_json(ctx), &flags)
    };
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
        var: ctx.var,
        base: process_env,
        warned: &warned,
    };
    let run = invocation(&shell_repo, &shell_dir, spec.as_ref(), plain, &deps)
        .map_err(|Stop::Refuse(text)| Failure::say(text))?;

    for line in warned.take() {
        drop(writeln!(ctx.err, "{line}"));
    }
    record_shell(ctx, ws, only.filter(|_repo| spec.is_some()))?;
    let mut env = Vars::new();

    if !agy {
        let (name, value) = code_mode_default(process_env.get(CODE_MODE_ENV).map(String::as_str));

        env.insert(name, value);
    }
    env.extend(run.env);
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
    let own = own_command(ctx);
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
    })
}

/// What starts `ws`'s agent with `extra` after its launch layers' arguments (`agentInvocation`).
///
/// `process_env` is the env the agent will be started over, which the dev shell's env and the git hooks are worked out from.
///
/// # Errors
/// The workspace or the root config cannot be read, a file cannot be written, or a repo's config or dev shell fails.
pub fn agent_invocation(
    env: &Env,
    io: &mut Io<'_>,
    ws: &str,
    extra: &[String],
    process_env: &Vars,
) -> Result<AgentInvocation, InvocationError> {
    invoke(&mut ctx_of(env, io), ws, extra, process_env).map_err(InvocationError::of)
}

/// The agent's first launch (`firstLaunch`): `--continue` stays only when the agent has a conversation to resume.
///
/// # Errors
/// As [`agent_invocation`].
pub fn first_launch(
    env: &Env,
    io: &mut Io<'_>,
    ws: &str,
    extra: &[String],
    process_env: &Vars,
) -> Result<AgentInvocation, InvocationError> {
    first_launch_in(&mut ctx_of(env, io), ws, extra, process_env)
}

/// [`first_launch`] over a command's context.
pub(crate) fn first_launch_in(
    ctx: &mut Ctx<'_>,
    ws: &str,
    extra: &[String],
    process_env: &Vars,
) -> Result<AgentInvocation, InvocationError> {
    let resume = read_workspace(ctx, ws)
        .and_then(|record| Ok((repo_names(&record)?, agent_of(&record)?)))
        .map(|(repos, agent)| can_resume(ctx, ws, &repos, &agent))
        .map_err(InvocationError::of)?;

    invoke(ctx, ws, &launch_args(extra, resume, extra), process_env).map_err(InvocationError::of)
}
