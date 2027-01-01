//! Generated files must never block a launch: a repo whose config does not load is reported to `warn` and left out.

use ob_shellview::Vocabulary;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_config::{
    Approvals, Json, Overrides, RootLayers, load_config_file, load_root_layers, registry,
    resolve_config,
};

use crate::agent_settings::{
    HookSettings, OrchestrationSettings, PLANS_DIR, WorkspaceSettings, agent_state_hooks,
    orchestration_settings, plugins_settings_file, workspace_settings,
};
use crate::brief::{
    Brief, approvals_section, check_wake_from_root, dev_shell_section, orchestrator_prompt,
    parse_gh_repos, render_brief,
};
use crate::file_links::{Ide, file_link_section};
use crate::plugins::{
    PluginSettings, bundled_mods_settings, mods_dir, mods_off, mods_settings, plugin_settings,
};

/// The config default, for when the root config does not load.
const DEFAULT_GATE_WAIT_SECONDS: u64 = 600;

const PLUGINS_FILE: &str = "plugins.settings.json";

const EXCLUDE_LIMIT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug)]
pub struct ScaffoldSite<'site> {
    pub root: &'site Path,
    pub home: &'site Path,
    pub package: &'site Path,
    pub agent_dir: &'site Path,
    /// None writes no hooks.
    pub hook_bin: Option<&'site str>,
    /// `CLAUDE_CONFIG_DIR`.
    pub claude_config: Option<&'site str>,
    /// `XDG_CACHE_HOME`.
    pub cache_home: Option<&'site str>,
    /// `OVERBRIDGE_IDE`, else `IDE_EDITOR`.
    pub ide_env: Option<&'site str>,
    pub vocabulary: Vocabulary,
}

#[derive(Clone, Copy, Debug)]
pub struct ScaffoldWorkspace<'ws> {
    pub name: &'ws str,
    /// In claim order.
    pub repos: &'ws [String],
    pub admin: bool,
    /// Started with `--local-dir`.
    pub local_dir: bool,
}

const fn hook_warning() -> &'static str {
    "WARNING: no hooks written: ob-hook is not installed (set OVERBRIDGE_HOOK_BIN or put ob-hook on PATH). This agent has no guard, no sidebar state and no history."
}

fn text_at<'json>(json: &'json Json, pointer: &str) -> Option<&'json str> {
    json.pointer(pointer).and_then(Json::as_str)
}

/// Package plugins, the user's mods, then bundled mods the user did not override.
///
/// A root config that does not load skips the user's mods with a warning; bundled ones stay.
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

    let off = layers
        .as_ref()
        .map_or_default(|loaded| mods_off(loaded.to_json()));

    base.merged(&mods).merged(&bundled).without(&off)
}

/// First repo's, else root `defaults`, else the environment's IDE (`ide_env`).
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

/// Root `defaults`, else the environment's IDE (`ide_env`).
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
            "warning: {fault}\nfile links follow $OVERBRIDGE_IDE or $IDE_EDITOR alone"
        )),
    }

    Ide::from_env(site.ide_env)
}

fn local_reads(ws: &ScaffoldWorkspace<'_>, layers: &Result<RootLayers, String>) -> Vec<String> {
    let dirs = || {
        let json = layers.as_ref().ok()?.to_json();

        json.pointer("/guard/localDirs")?
            .as_array()?
            .iter()
            .map(|dir| dir.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
    };

    ws.local_dir.then(dirs).flatten().unwrap_or_default()
}

fn repos_cache(site: &ScaffoldSite<'_>) -> PathBuf {
    site.cache_home
        .filter(|dir| !dir.is_empty())
        .map_or_else(|| site.home.join(".cache"), PathBuf::from)
        .join("overbridge")
        .join("github-repos.json")
}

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

/// A question waits for the user unless the root config says otherwise, also when it does not load.
fn question_timeout(layers: &Result<RootLayers, String>) -> String {
    layers
        .as_ref()
        .ok()
        .and_then(|root| root.to_json().pointer("/questionTimeout"))
        .and_then(Json::as_str)
        .unwrap_or("never")
        .to_owned()
}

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
        local_reads: &local_reads(ws, layers),
        hooks: &hooks,
        mcp_servers: &mcp_servers,
        bash_timeout_ms: bash_timeout_ms(ws.repos, layers, owner_of),
        question_timeout: &question_timeout(layers),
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

/// Writes the plugin settings a workspace Claude loads with `--settings`; returns their path.
///
/// They are also outside settings.json because Claude ignores a project's marketplaces in an untrusted folder.
/// Temp file and rename, as every tab's Claude launches at once.
///
/// # Errors
/// The file cannot be written.
pub fn scaffold_plugins(
    site: &ScaffoldSite<'_>,
    warn: &dyn Fn(&str),
) -> Result<PathBuf, ScaffoldError> {
    let layers: Result<RootLayers, String> =
        load_root_layers(&site.root.join("config.yml"), site.vocabulary)
            .map_err(|fault| fault.to_string());
    let plugins = workspace_plugins(site, &layers, warn);
    let file = site.root.join(".overbridge").join(PLUGINS_FILE);

    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent).map_err(ScaffoldError::of)?;
    }
    let settings = plugins_settings_file(&plugins, &question_timeout(&layers));
    ob_fs::write_atomic(&file, settings.as_bytes()).map_err(ScaffoldError::of)?;

    Ok(file)
}

/// Writes the settings an orchestration tab's Claude loads with `--settings`; returns their path.
///
/// They hold the hooks and guard (which applies the orchestrator's allow list via `OVERBRIDGE_TAB`), in the meta folder
/// so no Claude starting in a folder picks them up. Idempotent.
///
/// # Errors
/// A file or folder cannot be written.
pub fn scaffold_orchestration(
    site: &ScaffoldSite<'_>,
    tab: &str,
    warn: &dyn Fn(&str),
) -> Result<PathBuf, ScaffoldError> {
    let layers: Result<RootLayers, String> =
        load_root_layers(&site.root.join("config.yml"), site.vocabulary)
            .map_err(|fault| fault.to_string());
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
            question_timeout: &question_timeout(&layers),
        }),
    )?;

    Ok(file)
}

#[must_use]
pub fn orchestrator_system_prompt(site: &ScaffoldSite<'_>, warn: &dyn Fn(&str)) -> String {
    let layers: Result<RootLayers, String> =
        load_root_layers(&site.root.join("config.yml"), site.vocabulary)
            .map_err(|fault| fault.to_string());
    let ide = root_ide(site, &layers, warn);

    let sections = format!(
        "{}{}",
        file_link_section(ide.as_ref()),
        chat_section(layers.as_ref().ok().map(RootLayers::to_json))
    );

    orchestrator_prompt(site.root, &sections)
}

/// The GUI chat thread heads a `REPL` row with the call's `description`.
fn chat_section(root: Option<&Json>) -> &'static str {
    let enabled = root
        .and_then(|json| json.pointer("/gui-chat/enabled"))
        .and_then(Json::as_bool)
        .unwrap_or_default();
    if enabled {
        "\nGive every `REPL` call a `description` saying in a few words why it runs.\n"
    } else {
        ""
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ScaffoldError(String);

impl ScaffoldError {
    fn of(fault: impl std::fmt::Display) -> Self {
        Self(fault.to_string())
    }
}

/// Idempotent.
///
/// # Errors
/// A file cannot be written. A root config that does not load only warns, and defaults apply.
pub fn scaffold(
    site: &ScaffoldSite<'_>,
    ws: &ScaffoldWorkspace<'_>,
    warn: &dyn Fn(&str),
) -> Result<(), ScaffoldError> {
    let dir = site.root.join(ws.name);
    let meta = site.root.join(".overbridge");
    let config_file = site.root.join("config.yml");
    let layers: Result<RootLayers, String> =
        load_root_layers(&config_file, site.vocabulary).map_err(|fault| fault.to_string());
    let owners = registry(site.root);
    let owner_of = |repo: &str| {
        owners
            .iter()
            .find(|(name, _slug)| name == repo)
            .and_then(|(_name, slug)| slug.split('/').next().map(str::to_owned))
    };

    write_claude_settings(site, ws, &layers, &owner_of, warn)?;
    // A broken repo file must not lift what the root config asks approval for.
    let root_only = |repo: &str| {
        let loaded = layers.as_ref().ok()?;
        let owner = owner_of(repo);

        resolve_config(None, Some(repo), loaded.file(), loaded, owner.as_deref()).ok()
    };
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
    let approvals = repo_approvals(&configs, &root_only, warn);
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
        approvals_section(approvals.overridden(Overrides::read(site.root, Some(ws.name)).as_ref()),)
    );
    let cache = repos_cache(site);
    let listed = fs::read_to_string(&cache)
        .ok()
        .and_then(|text| parse_gh_repos(&text));
    let local_review =
        ob_config::needs_local_review(site.root, Some(ws.name), ws.repos, site.vocabulary);
    let check_wake = check_wake_from_root(layers.as_ref().ok().map(RootLayers::to_json));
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
    write(&Approvals::marker(&meta, ws.name), &approvals.marker_text())?;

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

/// A repo whose config does not load takes the root's answer.
fn repo_approvals(
    configs: &[(String, Result<Json, String>)],
    root_only: &dyn Fn(&str) -> Option<Json>,
    warn: &dyn Fn(&str),
) -> Approvals {
    Approvals::any(configs.iter().map(|(repo, config)| match config {
        Ok(json) => Approvals::from_config(json),
        Err(fault) => {
            warn(&format!(
                "{repo}: cannot read overbridge.yml for agent.approvals ({fault}). Its repo file is left out of the approvals"
            ));

            root_only(repo)
                .map_or_else(Approvals::default, |json| Approvals::from_config(&json))
        }
    }))
}

/// The longest check limit any of the workspace's repos allows, plus the queue wait and a margin.
fn bash_timeout_ms(
    repos: &[String],
    layers: &Result<RootLayers, String>,
    owner_of: &dyn Fn(&str) -> Option<String>,
) -> u64 {
    let Ok(loaded) = layers else {
        return bash_call_ms(&Json::Null, DEFAULT_AGENT_WAIT_SECONDS);
    };
    let wait = loaded
        .to_json()
        .pointer("/checkWake/agentWaitSeconds")
        .and_then(Json::as_u64)
        .unwrap_or(DEFAULT_AGENT_WAIT_SECONDS);
    let resolved = |repo: Option<&str>| {
        let owner = repo.and_then(owner_of);

        resolve_config(None, repo, loaded.file(), loaded, owner.as_deref()).ok()
    };

    std::iter::once(None)
        .chain(repos.iter().map(|repo| Some(repo.as_str())))
        .filter_map(resolved)
        .map(|config| bash_call_ms(&config, wait))
        .max()
        .unwrap_or_else(|| bash_call_ms(&Json::Null, wait))
}

const DEFAULT_AGENT_WAIT_SECONDS: u64 = 30;

fn bash_call_ms(config: &Json, wait_seconds: u64) -> u64 {
    const FLOOR_SECONDS: u64 = 600;
    const MARGIN_SECONDS: u64 = 30;

    let number = |pointer: &str| config.pointer(pointer).and_then(Json::as_u64);
    let limit = [
        "/checkQueue/timeoutSeconds",
        "/checkQueue/heavyTimeoutSeconds",
        "/checkQueue/maxTimeoutSeconds",
    ]
    .into_iter()
    .filter_map(number)
    .chain(
        config
            .pointer("/checkQueue/timeoutRules")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(|rule| rule.get("seconds").and_then(Json::as_u64)),
    )
    .max()
    .unwrap_or(0);

    limit
        .saturating_add(wait_seconds)
        .saturating_add(MARGIN_SECONDS)
        .max(FLOOR_SECONDS)
        .saturating_mul(1_000)
}

/// Claude enables these without asking.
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

fn prompt_seconds(json: &Json) -> Option<u64> {
    let on = |pointer: &str| json.pointer(pointer).and_then(Json::as_bool) == Some(true);

    (on("/request/enabled") && on("/request/prompts"))
        .then(|| {
            json.pointer("/request/promptTimeoutSeconds")
                .and_then(Json::as_u64)
        })
        .flatten()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{bash_call_ms, chat_section, repo_approvals};

    #[rstest::rstest]
    #[case::on(serde_json::json!({ "gui-chat": { "enabled": true } }), true)]
    #[case::off(serde_json::json!({ "gui-chat": { "enabled": false } }), false)]
    #[case::unset(serde_json::json!({}), false)]
    fn a_script_description_is_asked_for_only_with_the_chat_on(
        #[case] root: serde_json::Value,
        #[case] asked: bool,
    ) {
        assert_eq!(chat_section(Some(&root)).contains("`description`"), asked);
    }

    #[rstest::rstest]
    #[case::short_limits_keep_ten_minutes(serde_json::json!({ "checkQueue": { "timeoutSeconds": 120 } }), 30, 600_000)]
    #[case::the_longest_limit_wins(serde_json::json!({ "checkQueue": { "timeoutSeconds": 1800, "maxTimeoutSeconds": 480 } }), 30, 1_860_000)]
    #[case::a_rule_counts(serde_json::json!({ "checkQueue": { "timeoutRules": [{ "match": "e2e", "seconds": 900 }] } }), 30, 960_000)]
    #[case::a_longer_queue_wait_counts(serde_json::json!({ "checkQueue": { "timeoutSeconds": 1800 } }), 300, 2_130_000)]
    fn the_bash_call_outlasts_a_check(
        #[case] config: serde_json::Value,
        #[case] wait: u64,
        #[case] expected: u64,
    ) {
        assert_eq!(bash_call_ms(&config, wait), expected);
    }

    #[test]
    fn a_broken_repo_file_keeps_the_root_approvals() {
        let configs = [("app".to_owned(), Err("shell: bad".to_owned()))];
        let root = |_: &str| Some(json!({"agent": {"approvals": {"docs": true}}}));
        let approvals = repo_approvals(&configs, &root, &|_| {});

        assert_eq!(approvals.kinds(), ["docs", "comments"]);
    }
}
