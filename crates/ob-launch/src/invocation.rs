//! What starts a workspace's agent. Its tests replay the frozen recording `tests/golden/agent-invocation.json`.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_config::load_root_layers;
use ob_devshell::{CaptureError, Deps, Invocation as ShellRun, Spec, Stop, System, invocation};
use ob_fs::liveness::pid_alive;
use ob_fs::planning::Planning;
use ob_gitrun::{Git, GitOutput};
use ob_proto::gui::{AgentSettings, SettingSource};
use ob_proto::state::AgentLaunch;
use ob_proto::state_view::Record;
use ob_pty::policy::launch_args;
use ob_pty::supervise::read_launcher;
use ob_ws::{
    CODE_MODE_ENV, GitSite, LaunchRole, PreCommit, admin_prompt, agent_git_env, claude_trust,
    code_mode_default, hooks_off_env, is_empty_launch, is_review, layer_launch, layer_role,
    mcp_config, mods_off, record_launched_off, repo_config, resolve_settings, role_launch,
    scaffold_plugins, scratch_env,
};
use serde_json::{Value, json};

use crate::chosen::{Chosen, chosen_orchestrator};
use crate::failure::Failure;
use crate::planning;
use crate::site::{
    Site, SiteFiles, agent_dir, can_resume, claude_config, current_launch, on_path, own_command,
    scaffold, trusted,
};
use crate::state::{agent_of, read_workspace, repo_names};

/// For each git read deciding whether the hooks folder is needed.
const GIT_READ_LIMIT: Duration = Duration::from_secs(30);

pub type Vars = BTreeMap<String, String>;

/// `env` is added to the caller's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentInvocation {
    pub cmd: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vars,
    /// Lets a restart drop launch-set names the settings no longer set.
    pub launch_env: Vec<String>,
}

impl AgentInvocation {
    /// `GET /ws/<ws>/spawn/agent`, schema `gui-spawn`.
    #[must_use]
    pub fn spawn_spec(&self) -> Value {
        json!({ "argv": self.cmd, "env": self.env, "cwd": self.cwd })
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct InvocationError(String);

impl InvocationError {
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

/// `--name <ws>` names the session, so `ListAgents` and `SendMessage` reach it by that name.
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

/// None when the role sets neither model nor effort.
pub(crate) fn role_of(root: &Value, role: &str) -> Option<AgentLaunch> {
    let entry = root.pointer(&format!("/agentRoles/{role}"))?;
    let field = |key: &str| entry.get(key).and_then(Value::as_str);
    let launch = role_launch(field("model"), field("effort"));

    (!is_empty_launch(&launch)).then_some(launch)
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64() * 1000.0)
}

fn over(base: Option<AgentLaunch>, over: Option<AgentLaunch>) -> Option<AgentLaunch> {
    match (base, over) {
        (Some(base), Some(over)) => Some(layer_role(&base, &over)),
        (base, over) => over.or(base),
    }
}

/// `implementer`, under a planning run's choice, under `check-wake` for an agent started by a finished check.
fn workspace_role(
    root: &Value,
    planning: Option<&Planning>,
    role: LaunchRole,
) -> Option<AgentLaunch> {
    let planning = planning
        .map(|chosen| role_launch(chosen.model.as_deref(), chosen.effort.as_deref()))
        .filter(|launch| !is_empty_launch(launch));
    let implementer = over(role_of(root, "implementer"), planning);
    let wake = match role {
        LaunchRole::Implementer => None,
        LaunchRole::CheckWake => role_of(root, "check-wake"),
    };

    over(implementer, wake)
}

/// The repo whose `agent-roles` the workspace follows: the first it was given.
fn first_repo(record: &serde_json::Map<String, Value>) -> Option<&str> {
    Record::new("", record).repo_names()?.into_iter().next()
}

/// The workspace's own launch settings override the root's `agent-launch`.
fn launch_of_workspace(
    site: &Site<'_>,
    ws: &str,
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
        .then(|| {
            let roles = layers.json_for_repo(first_repo(record));
            let planning = planning::at_launch(&site.env.meta(), ws, &roles, now_ms());
            workspace_role(&roles, planning.as_ref(), role)
        })
        .flatten();

    Ok(role.map_or_else(|| own.clone(), |role| layer_role(&role, &own)))
}

/// None for an agent that takes no model or effort.
///
/// # Errors
/// An unreadable config, state or workspace.
pub fn agent_settings(env: &ob_env::Env, ws: &str) -> Result<Option<AgentSettings>, Failure> {
    if ws == "@root" {
        return orchestrator_settings(env).map(Some);
    }
    let record = read_workspace(env, ws)?;

    if agent_of(&record)? != "claude" {
        return Ok(None);
    }
    let parsed = load_root_layers(&env.root.join("config.yml"))
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let layers = &parsed.json_for_repo(first_repo(&record));
    let root: Option<AgentLaunch> = layers
        .pointer("/agentLaunch/claude")
        .and_then(|found| serde_json::from_value(found.clone()).ok());
    let own = current_launch(&record)?;
    let planning = ob_fs::planning::read(&env.meta(), ws);
    let role = workspace_role(layers, planning.as_ref(), LaunchRole::Implementer);
    let mut settings = resolve_settings(&own, root.as_ref(), role.as_ref());

    // a setting of the workspace's own or of `agent-launch` wins, so the reason would explain nothing
    if settings.effort.source == SettingSource::Role {
        settings.reason = planning.and_then(|chosen| chosen.reason);
    }

    Ok(Some(settings))
}

fn orchestrator_settings(env: &ob_env::Env) -> Result<AgentSettings, Failure> {
    let parsed = load_root_layers(&env.root.join("config.yml"))
        .map_err(|fault| Failure::say(fault.to_string()))?;

    Ok(orchestrator_layers(
        parsed.to_json(),
        chosen_orchestrator(&env.meta()),
    ))
}

fn orchestrator_layers(root: &Value, chosen: Chosen) -> AgentSettings {
    let role = role_of(root, "orchestrator");
    let settings = resolve_settings(&chosen.own(), None, role.as_ref());

    AgentSettings {
        error: chosen.error,
        ..settings
    }
}

/// The tool server is `ob mcp`, from `OVERBRIDGE_OB` or `PATH`; an agent with none is told so.
pub fn mcp_json(site: &mut Site<'_>) -> String {
    mcp_json_with(site, false)
}

/// Adds the browser panel's `DevTools` server when the root config's `guard.browser-mcp` is on.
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
            "WARNING: ob is not installed, so this agent has no mcp__overbridge__* tools. Set OVERBRIDGE_OB or put ob on PATH."
        ));
    }

    mcp_config(bin.as_deref(), browser)
}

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

fn git_in(env: &Vars, dir: &Path, args: &[&str]) -> Option<String> {
    Git::at(dir)
        .args(args)
        .env_clear()
        .envs(env)
        .run(GIT_READ_LIMIT)
        .ok()
        .map(GitOutput::trimmed)
        .filter(|found| found.ok)
        .map(|found| found.stdout)
}

/// A repo whose config fails to load is left out, so its hooks run as written.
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

/// Recorded for `add`, which warns when another repo's tools would leak into the shell.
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

/// Launch layers' arguments, then the caller's, then an admin workspace's prompt.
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

/// User settings only, so the brief in the workspace's `CLAUDE.md` is passed by hand. These go last,
/// to win over a launch setting's own.
fn review_flags(folder: &Path) -> Result<[String; 4], Failure> {
    let brief =
        std::fs::read_to_string(folder.join("CLAUDE.md")).map_err(|fault| io_failure(&fault))?;

    Ok([
        "--append-system-prompt".to_owned(),
        brief,
        "--setting-sources".to_owned(),
        "user".to_owned(),
    ])
}

/// Claude reads `.claude/settings.json` only from its own folder, so a start outside the workspace folder loads the workspace's own copy.
fn settings_file(
    site: &Site<'_>,
    ws: &str,
    start: &Path,
    review: bool,
    warned: &RefCell<Vec<String>>,
) -> Result<PathBuf, Failure> {
    // a review start reads no project settings, so the workspace's hooks come from the copy too
    if review || start != site.env.root.join(ws) {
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

/// Claude Code writes OSC 8 links only to terminals it knows, and it sees the tmux or session host around it. Both show
/// them or keep the label. An inherited value, `0` included, wins.
pub(crate) fn hyperlink_default(inherited: &Vars) -> (String, String) {
    const NAME: &str = "FORCE_HYPERLINK";
    let value = inherited.get(NAME).map_or("1", String::as_str);
    (NAME.to_owned(), value.to_owned())
}

/// A review agent runs no git hook; any other runs the repo's own through the forwarding scripts.
fn git_env(at: &GitSite<'_>, review: bool, repos: &[String], seen: &Vars) -> Result<Vars, Failure> {
    if review {
        return Ok(hooks_off_env(seen));
    }
    let configs = loaded_repo_configs(at.root, at.ws, repos);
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

    agent_git_env(at, seen, &hooks, &git_in).map_err(|fault| io_failure(&fault))
}

/// Writes the scaffold, trust and dev-shell record files before assembling the env.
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
            "{ws} was made for agy, which overbridge no longer runs. Remove it with `overbridge rm {ws}`"
        )));
    }
    let launch = launch_of_workspace(site, ws, &record, &agent, role)?;
    // its worktrees hold someone else's PR, so nothing in them runs by itself
    let review = is_review(&record);

    scaffold(site, ws)?;
    let root = site.env.root.clone();
    let folder = root.join(ws);
    let start = PathBuf::from(agent_dir(site.env, site.var, ws, &repos));

    let off = load_root_layers(&root.join("config.yml"))
        .map_or_default(|loaded| mods_off(loaded.to_json()));
    // the Settings screen compares this with the choice, to say which agents still wait for it. A spec read while the
    // agent runs starts nothing, so it keeps what that agent launched with.
    let running =
        read_launcher(&root.join(".overbridge"), ws).is_some_and(|held| pid_alive(held.pid));
    if !running {
        record_launched_off(&folder, &off).map_err(|fault| io_failure(&fault))?;
    }

    trust(site, &folder, &start)?;
    // a dev shell and the repo's own `overbridge.yml` both run what the worktree says
    let only = match repos.as_slice() {
        [only] if !review => Some(only.as_str()),
        _ => None,
    };
    let spec = match only {
        Some(repo) => repo_config(&root, &folder.join(repo), repo)
            .map_err(|fault| Failure::say(fault.to_string()))
            .map(|config| Spec::from_config(&config))?,
        None => None,
    };
    let warned = RefCell::new(Vec::new());
    let mut flags = agent_flags(&record, &launch, extra);
    if review {
        flags.extend(review_flags(&folder)?);
    }
    let settings = settings_file(site, ws, &start, review, &warned)?;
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
    let (name, value) = hyperlink_default(process_env);
    env.insert(name, value);
    env.extend(run.env);
    let launch_env = launch.env.keys().cloned().collect();
    env.extend(launch.env);
    let seen: Vars = process_env
        .iter()
        .chain(env.iter())
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let own = own_command(site.var);
    let at = GitSite {
        providers: site.providers,
        root: &root,
        ws,
        own: &own,
        screen: ob_proc::next_major(),
    };
    env.extend(git_env(&at, review, &repos, &seen)?);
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

/// `--continue` stays only when there is a conversation to resume.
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

    #[test]
    fn the_orchestrator_reads_its_own_role_and_no_other() {
        let root = json!({
            "agentLaunch": {"claude": {"args": ["--model", "root"]}},
            "agentRoles": {
                "implementer": {"model": "i", "effort": "low"},
                "orchestrator": {"model": "o"},
            },
        });

        let settings = orchestrator_layers(&root, Chosen::default());

        assert_eq!(
            (settings.model.value, settings.effort.value),
            (Some("o".to_owned()), None)
        );
    }

    #[test]
    fn the_users_choice_for_the_orchestrator_wins_over_its_role() {
        let root = json!({"agentRoles": {"orchestrator": {"model": "o"}}});
        let chosen = Chosen::default().replaced_by(Some(ob_ws::launch_of(
            BTreeMap::new(),
            vec!["--model".to_owned(), "haiku".to_owned()],
        )));

        let settings = orchestrator_layers(&root, chosen);

        assert_eq!(
            (
                settings.model.value.as_deref(),
                settings.model.base.as_deref()
            ),
            (Some("haiku"), Some("o"))
        );
    }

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
        let got = workspace_role(&root, None, role).map(|found| layer_role(&found, &own).args);

        assert_eq!(got.unwrap_or_default(), want);

        Ok(())
    }

    #[test]
    fn a_workspace_follows_the_first_repo_added_to_it() {
        let record = json!({"repos": {"web": {}, "api": {}}});

        assert_eq!(record.as_object().and_then(first_repo), Some("web"));
        assert_eq!(first_repo(&serde_json::Map::new()), None);
    }

    #[test]
    fn a_planning_choice_sits_over_the_implementer() -> Result<(), serde_json::Error> {
        let root: Value = serde_json::from_str(BOTH)?;
        let chosen = Planning {
            effort: Some("max".to_owned()),
            ..Planning::default()
        };
        let got = workspace_role(&root, Some(&chosen), LaunchRole::Implementer);

        assert_eq!(
            got.map(|found| found.args),
            Some(
                ["--model", "i", "--effort", "max"]
                    .map(str::to_owned)
                    .to_vec()
            )
        );

        Ok(())
    }
}
