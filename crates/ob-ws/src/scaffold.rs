//! The files that bind an agent to a workspace (`scaffold` in `src/scaffold.ts`): the `.claude/settings.json` and its copy in the meta
//! folder, the brief, the zero-comments marker and, for agy, its `.agents` files.
//!
//! The builders live in the sibling modules; this one reads what they are built from (the root config, each repo's
//! `overbridge.yml`, the package and the user's mods) and writes the results. The generated files must never block a launch, so a
//! repo whose config does not load is reported to `warn` and left out.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_config::{Json, RootLayers, load_config_file, load_root_layers, registry, resolve_config};

use crate::agent_settings::{
    HookSettings, OrchestrationSettings, PLANS_DIR, WorkspaceSettings, agent_state_hooks,
    orchestration_settings, plugins_settings_file, workspace_settings,
};
use crate::agy::{AgyScaffold, REQUIRED_SKILLS, agy_skills, scaffold_agy};
use crate::brief::{
    Brief, dev_shell_section, orchestrator_prompt, parse_gh_repos, render_brief, wording_from_root,
    zero_comments_section,
};
use crate::file_links::{Ide, file_link_section};
use crate::plugins::{
    PluginSettings, bundled_mods_settings, mods_dir, mods_settings, plugin_settings,
};

/// The agent gate's wait when the root config does not load (the config default).
const DEFAULT_GATE_WAIT_SECONDS: u64 = 600;

/// The plugin settings in the meta folder.
const PLUGINS_FILE: &str = "plugins.settings.json";

/// How long the git call that finds a repo's exclude file may run.
const EXCLUDE_LIMIT: Duration = Duration::from_secs(30);

/// Where a workspace's files are made and what they are made from.
#[derive(Clone, Copy, Debug)]
pub struct ScaffoldSite<'site> {
    pub root: &'site Path,
    pub home: &'site Path,
    /// The installed overbridge package: its plugins, bundled mods and skills.
    pub package: &'site Path,
    /// The folder the workspace's agent starts in.
    pub agent_dir: &'site Path,
    /// The `ob-hook` binary; none writes no hooks.
    pub hook_bin: Option<&'site str>,
    /// `CLAUDE_CONFIG_DIR`.
    pub claude_config: Option<&'site str>,
    /// `XDG_CACHE_HOME`.
    pub cache_home: Option<&'site str>,
    /// `OVERBRIDGE_IDE`.
    pub ide_env: Option<&'site str>,
}

/// What `state.json` says of the workspace.
#[derive(Clone, Copy, Debug)]
pub struct ScaffoldWorkspace<'ws> {
    pub name: &'ws str,
    /// The repos it holds, in claim order.
    pub repos: &'ws [String],
    pub agy: bool,
    pub admin: bool,
    /// Its own zero-comments setting; none follows each repo's config.
    pub zero_comments: Option<bool>,
}

const fn hook_warning() -> &'static str {
    "WARNING: no hooks written: ob-hook is not installed (set OVERBRIDGE_HOOK_BIN or put ob-hook on PATH). This agent has no guard, no sidebar state and no history."
}

fn text_at<'json>(json: &'json Json, pointer: &str) -> Option<&'json str> {
    json.pointer(pointer).and_then(Json::as_str)
}

/// What a workspace Claude loads: the package's plugins, the user's mods, then the bundled mods the user did not override.
/// A root config that does not load names no mods folder, so the user's mods are skipped with a warning and the bundled ones stay on.
fn workspace_plugins(
    site: &ScaffoldSite<'_>,
    layers: &Result<RootLayers, String>,
    warn: &dyn Fn(&str),
) -> PluginSettings {
    let base = plugin_settings(site.package);
    let (mods, bundled) = match layers {
        Ok(loaded) => {
            let json = loaded.to_json();
            let dir = mods_dir(
                text_at(json, "/modsDir"),
                site.home,
                site.claude_config,
                site.root,
            );

            (
                mods_settings(&dir, warn),
                json.pointer("/bundledMods")
                    .and_then(Json::as_bool)
                    .unwrap_or(true),
            )
        }
        Err(fault) => {
            warn(&format!(
                "warning: could not load the Claude Code mods: {fault}"
            ));

            (PluginSettings::default(), true)
        }
    };
    let bundled = if bundled {
        bundled_mods_settings(&site.package.join("mods"), &mods.user_mod_names(), warn)
    } else {
        PluginSettings::default()
    };

    base.merged(&mods).merged(&bundled)
}

/// The `ide` the file links follow: the first repo's, else the root `defaults`, else `$OVERBRIDGE_IDE`.
fn workspace_ide(
    site: &ScaffoldSite<'_>,
    layers: &Result<RootLayers, String>,
    configs: &[(String, Result<Json, String>)],
    warn: &dyn Fn(&str),
) -> Option<Ide> {
    let mut found = None;

    for (repo, config) in configs {
        match config {
            Ok(json) => {
                if found.is_none() {
                    found = json.get("ide").and_then(Ide::from_config);
                }
            }
            Err(fault) => warn(&format!(
                "warning: {fault}\n{repo}'s ide is left out of the file links in CLAUDE.md"
            )),
        }
    }

    if found.is_some() {
        return found;
    }

    root_ide(site, layers, warn)
}

/// The `ide` of the root `defaults`, else `$OVERBRIDGE_IDE` (`rootIde` in `src/scaffold.ts`).
fn root_ide(
    site: &ScaffoldSite<'_>,
    layers: &Result<RootLayers, String>,
    warn: &dyn Fn(&str),
) -> Option<Ide> {
    let resolved = layers.as_ref().map_err(Clone::clone).and_then(|loaded| {
        resolve_config(None, None, loaded.file(), loaded, None).map_err(|fault| fault.to_string())
    });

    match resolved {
        Ok(json) => {
            if let Some(ide) = json.get("ide").and_then(Ide::from_config) {
                return Some(ide);
            }
        }
        Err(fault) => warn(&format!(
            "warning: {fault}\nfile links follow $OVERBRIDGE_IDE alone"
        )),
    }

    Ide::from_env(site.ide_env)
}

/// The skill folders Claude loads from: the user's, then each installed plugin's.
fn skill_dirs(site: &ScaffoldSite<'_>) -> Vec<PathBuf> {
    let config = site
        .claude_config
        .filter(|dir| !dir.is_empty())
        .map_or_else(|| site.home.join(".claude"), PathBuf::from);
    let mut dirs = vec![config.join("skills")];
    let installed = fs::read_to_string(config.join("plugins").join("installed_plugins.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Json>(&text).ok());
    let plugins = installed
        .as_ref()
        .and_then(|json| json.get("plugins"))
        .and_then(Json::as_object);

    for entries in plugins.into_iter().flat_map(|map| map.values()) {
        for entry in entries.as_array().into_iter().flatten() {
            if let Some(path) = text_at(entry, "/installPath").filter(|path| !path.is_empty()) {
                dirs.push(Path::new(path).join("skills"));
            }
        }
    }

    dirs
}

/// `<xdg cache or ~/.cache>/overbridge/github-repos.json`.
fn repos_cache(site: &ScaffoldSite<'_>) -> PathBuf {
    site.cache_home
        .filter(|dir| !dir.is_empty())
        .map_or_else(|| site.home.join(".cache"), PathBuf::from)
        .join("overbridge")
        .join("github-repos.json")
}

/// What the agent-state hooks are written from: the hook binary and the root config's gate and prompt waits.
fn hook_settings<'site>(
    site: &ScaffoldSite<'site>,
    layers: &Result<RootLayers, String>,
) -> HookSettings<'site> {
    let json = layers.as_ref().ok().map(RootLayers::to_json);

    HookSettings {
        bin: site.hook_bin,
        gate_wait_seconds: json
            .and_then(|root| root.pointer("/agentGate/waitSeconds"))
            .and_then(Json::as_u64)
            .unwrap_or(DEFAULT_GATE_WAIT_SECONDS),
        prompt_seconds: json.and_then(prompt_seconds),
    }
}

/// The workspace's Claude settings (both copies) and the plans folder's git exclusion in each repo.
fn write_claude_settings(
    site: &ScaffoldSite<'_>,
    ws: &ScaffoldWorkspace<'_>,
    layers: &Result<RootLayers, String>,
    owner_of: &dyn Fn(&str) -> Option<String>,
    warn: &dyn Fn(&str),
) -> Result<(), ScaffoldError> {
    let dir = site.root.join(ws.name);
    let meta = site.root.join(".overbridge");
    fs::create_dir_all(dir.join(".claude")).map_err(ScaffoldError::of)?;
    let mcp_servers = agent_mcp_servers(site, ws, layers, &owner_of, warn);
    let plugins = workspace_plugins(site, layers, warn);
    if site.hook_bin.is_none() {
        warn(hook_warning());
    }
    let hooks = agent_state_hooks(&hook_settings(site, layers));
    let scratch = meta.join("tmp").join(ws.name);
    make_private(&scratch)?;
    let settings = workspace_settings(&WorkspaceSettings {
        name: ws.name,
        root: site.root,
        scratch: &scratch,
        plugins: &plugins,
        admin: ws.admin,
        hooks: &hooks,
        mcp_servers: &mcp_servers,
    });

    write(&dir.join(".claude").join("settings.json"), &settings)?;
    write(
        &meta
            .join("workspaces")
            .join(format!("{}.settings.json", ws.name)),
        &settings,
    )?;

    for repo in ws.repos {
        if let Err(fault) =
            ob_git::exclude_in_repo(&dir.join(repo), &format!("/{PLANS_DIR}/"), EXCLUDE_LIMIT)
        {
            warn(&format!(
                "warning: {fault}\n{repo}'s git status may list {PLANS_DIR}"
            ));
        }
    }

    Ok(())
}

/// (Re)write the plugin settings a workspace Claude loads with `--settings` and return their path (`scaffoldPlugins` in `src/scaffold.ts`).
///
/// Claude ignores a project's marketplaces in a folder it does not trust, so the agent gets them here as well as in its settings.json.
/// The file is written through a temp file and a rename: every tab's Claude launches at once, and none may read a half-written one.
///
/// # Errors
/// The file could not be written.
pub fn scaffold_plugins(
    site: &ScaffoldSite<'_>,
    warn: &dyn Fn(&str),
) -> Result<PathBuf, ScaffoldError> {
    let layers: Result<RootLayers, String> =
        load_root_layers(&site.root.join("config.yml")).map_err(|fault| fault.to_string());
    let plugins = workspace_plugins(site, &layers, warn);
    let file = site.root.join(".overbridge").join(PLUGINS_FILE);
    let temp = file.with_extension(format!("json.{}.tmp", std::process::id()));

    write(&temp, &plugins_settings_file(&plugins))?;
    fs::rename(&temp, &file).map_err(ScaffoldError::of)?;

    Ok(file)
}

/// (Re)write the settings an orchestration tab's Claude loads with `--settings` and return their path (`scaffoldOrchestration`).
///
/// They hold the agent-state hooks and the guard, which sees `OVERBRIDGE_TAB` and applies the orchestrator's allow list. They live in
/// the meta folder, so no Claude starting in a folder picks them up. Idempotent.
///
/// # Errors
/// A file or folder could not be written.
pub fn scaffold_orchestration(
    site: &ScaffoldSite<'_>,
    tab: &str,
    warn: &dyn Fn(&str),
) -> Result<PathBuf, ScaffoldError> {
    let layers: Result<RootLayers, String> =
        load_root_layers(&site.root.join("config.yml")).map_err(|fault| fault.to_string());
    let plugins = plugin_settings(site.package);
    let folder = site.root.join(".overbridge").join("orchestration");
    let plans = folder.join("plans");

    if site.hook_bin.is_none() {
        warn(hook_warning());
    }
    let hooks = agent_state_hooks(&hook_settings(site, &layers));
    fs::create_dir_all(&plans).map_err(ScaffoldError::of)?;
    let file = folder.join(format!("{tab}.settings.json"));

    write(
        &file,
        &orchestration_settings(&OrchestrationSettings {
            tab,
            root: site.root,
            plugins: &plugins,
            hooks: &hooks,
            plans_dir: &plans,
        }),
    )?;

    Ok(file)
}

/// The orchestrator's brief, appended to its system prompt (`orchestratorPrompt`).
///
/// It names the root, then the file links the root `ide` (or `$OVERBRIDGE_IDE`) gives.
#[must_use]
pub fn orchestrator_system_prompt(site: &ScaffoldSite<'_>, warn: &dyn Fn(&str)) -> String {
    let layers: Result<RootLayers, String> =
        load_root_layers(&site.root.join("config.yml")).map_err(|fault| fault.to_string());
    let ide = root_ide(site, &layers, warn);

    orchestrator_prompt(site.root, &file_link_section(ide.as_ref()))
}

/// A scaffold file that could not be written, or an agent file that could not be set up.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ScaffoldError(String);

impl ScaffoldError {
    fn of(fault: impl std::fmt::Display) -> Self {
        Self(fault.to_string())
    }
}

/// (Re)write the files that bind the agent to workspace `ws`. Idempotent.
///
/// # Errors
/// A file could not be written. A root config that does not load is a warning, and the files are written with the defaults.
pub fn scaffold(
    site: &ScaffoldSite<'_>,
    ws: &ScaffoldWorkspace<'_>,
    warn: &dyn Fn(&str),
) -> Result<(), ScaffoldError> {
    let dir = site.root.join(ws.name);
    let meta = site.root.join(".overbridge");
    let config_file = site.root.join("config.yml");
    let layers: Result<RootLayers, String> =
        load_root_layers(&config_file).map_err(|fault| fault.to_string());
    let owners = registry(site.root);
    let owner_of = |repo: &str| {
        owners
            .iter()
            .find(|(name, _slug)| name == repo)
            .and_then(|(_name, slug)| slug.split('/').next().map(str::to_owned))
    };

    write_claude_settings(site, ws, &layers, &owner_of, warn)?;
    let configs: Vec<(String, Result<Json, String>)> = ws
        .repos
        .iter()
        .map(|repo| {
            let loaded = layers
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|root_layers| {
                    load_config_file(
                        &dir.join(repo).join("overbridge.yml"),
                        Some(repo),
                        root_layers,
                        owner_of(repo).as_deref(),
                    )
                    .map_err(|fault| fault.to_string())
                });

            (repo.clone(), loaded)
        })
        .collect();
    let zero_comments = ws
        .zero_comments
        .unwrap_or_else(|| repos_zero_comments(&configs, warn));
    let with_shell: Vec<&str> = configs
        .iter()
        .filter(|(_repo, config)| {
            config
                .as_ref()
                .is_ok_and(|json| json.get("shell").is_some())
        })
        .map(|(repo, _config)| repo.as_str())
        .collect();
    let ide = workspace_ide(site, &layers, &configs, warn);
    let sections = format!(
        "{}{}{}",
        dev_shell_section(ws.repos.len(), &with_shell),
        file_link_section(ide.as_ref()),
        zero_comments_section(zero_comments)
    );
    let cache = repos_cache(site);
    let listed = fs::read_to_string(&cache)
        .ok()
        .and_then(|text| parse_gh_repos(&text));
    let (local_review, check_wake) =
        wording_from_root(layers.as_ref().ok().map(RootLayers::to_json));
    let brief = render_brief(&Brief {
        workspace: ws.name,
        dir: &dir,
        agent_dir: site.agent_dir,
        local_review,
        check_wake,
        sections: &sections,
        repos_cache: &cache,
        repos: listed.as_deref(),
    });

    write(&dir.join("CLAUDE.md"), &brief)?;
    zero_comments_marker(&meta, ws.name, zero_comments)?;

    if ws.agy {
        let skills = agy_skills(site.package, &REQUIRED_SKILLS, &skill_dirs(site));

        scaffold_agy(
            &AgyScaffold {
                workspace: ws.name,
                root: site.root,
                dir: &dir,
                brief: &brief,
                bin: site.hook_bin,
                skills: &skills,
            },
            warn,
        )
        .map_err(ScaffoldError::of)?;
    }

    Ok(())
}

fn make_private(dir: &Path) -> Result<(), ScaffoldError> {
    use std::os::unix::fs::DirBuilderExt as _;

    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(ScaffoldError::of)
}

fn write(path: &Path, text: &str) -> Result<(), ScaffoldError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(ScaffoldError::of)?;
    }

    fs::write(path, text).map_err(ScaffoldError::of)
}

/// The marker the agent hook reads for the mode: present while it is on, gone while it is off.
fn zero_comments_marker(meta: &Path, ws: &str, on: bool) -> Result<(), ScaffoldError> {
    let file = meta.join("agent").join(format!("{ws}.zero-comments"));

    if on {
        return write(&file, "");
    }

    match fs::remove_file(&file) {
        Err(fault) if fault.kind() != std::io::ErrorKind::NotFound => Err(ScaffoldError::of(fault)),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// Any repo's `agent.zero-comments`; a repo whose config does not load counts as off.
fn repos_zero_comments(configs: &[(String, Result<Json, String>)], warn: &dyn Fn(&str)) -> bool {
    let mut any = false;

    for (repo, config) in configs {
        match config {
            Ok(json) => {
                any |= json.pointer("/agent/zeroComments").and_then(Json::as_bool) == Some(true);
            }
            Err(fault) => warn(&format!(
                "{repo}: cannot read overbridge.yml for agent.zero-comments ({fault}); zero-comments mode is off for it"
            )),
        }
    }

    any
}

/// The root config's MCP servers of the repo the agent starts in, which Claude enables without asking.
fn agent_mcp_servers(
    site: &ScaffoldSite<'_>,
    ws: &ScaffoldWorkspace<'_>,
    layers: &Result<RootLayers, String>,
    owner_of: &dyn Fn(&str) -> Option<String>,
    warn: &dyn Fn(&str),
) -> Vec<String> {
    let dir = site.root.join(ws.name);
    let Some(repo) = ws
        .repos
        .iter()
        .find(|repo| dir.join(repo) == site.agent_dir)
    else {
        return Vec::new();
    };
    let resolved = layers.as_ref().map_err(Clone::clone).and_then(|loaded| {
        resolve_config(
            None,
            Some(repo),
            loaded.file(),
            loaded,
            owner_of(repo).as_deref(),
        )
        .map_err(|fault| fault.to_string())
    });

    match resolved {
        Ok(json) => json
            .get("mcpServers")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect(),
        Err(fault) => {
            warn(&format!(
                "warning: {fault}\nClaude will ask before starting {repo}'s .mcp.json servers"
            ));

            Vec::new()
        }
    }
}

/// The permission prompt's wait, when `request.prompts` is on.
fn prompt_seconds(json: &Json) -> Option<u64> {
    let on = |pointer: &str| json.pointer(pointer).and_then(Json::as_bool) == Some(true);

    (on("/request/enabled") && on("/request/prompts"))
        .then(|| {
            json.pointer("/request/promptTimeoutSeconds")
                .and_then(Json::as_u64)
        })
        .flatten()
}
