//! The config of one checkout: the file a path names, under the root's layers.

use std::path::{Path, PathBuf};

use ob_config::{
    ConfigError, Json, ProviderOverrides, RootLayers, load_config_file, load_root_layers,
    parse_yaml, provider_overrides,
};
use ob_env::env::{Env, absolute, repo_of};
use ob_git::worktree::Git;

/// Why a command was refused, worded as the CLI prints it after `overbridge: `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal(pub String);

impl Refusal {
    pub fn of(message: impl std::fmt::Display) -> Self {
        Self(message.to_string())
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self(message)
    }
}

impl From<&str> for Refusal {
    fn from(message: &str) -> Self {
        Self(message.to_owned())
    }
}

/// The config file a path names, and the repo and owner it is in.
#[derive(Debug)]
pub struct Target {
    pub file: PathBuf,
    pub repo: Option<String>,
    pub owner: Option<String>,
}

/// The target `arg` names, else the checkout of the working folder.
///
/// # Errors
/// The repo registry cannot be read.
pub fn target(
    env: &Env,
    git: &dyn Git,
    layers: &RootLayers,
    arg: Option<&str>,
) -> Result<Target, Refusal> {
    let given = arg.map_or_else(
        || git.toplevel(&env.cwd).unwrap_or_else(|| env.cwd.clone()),
        |part| absolute(&env.cwd, Path::new(part)),
    );
    let (file, folder) = if given.is_file() {
        let folder = given
            .parent()
            .map_or_else(|| given.clone(), Path::to_path_buf);

        (given, folder)
    } else {
        (given.join(ob_config::CONFIG_FILE), given)
    };
    let repo = repo_of(&env.root, &folder);
    let owner = match repo.as_deref() {
        Some(name) => ob_env::repos::owner_of(env, layers.to_json(), name)
            .ok_or_else(|| Refusal::of("cannot read repos.toml"))?,
        None => None,
    };

    Ok(Target { file, repo, owner })
}

/// What detecting the providers of one worktree reads from config.
#[derive(Debug)]
pub struct ProviderConfig {
    pub dir: PathBuf,
    pub config: Json,
    pub overrides: ProviderOverrides,
}

/// The resolved config and `providers` entries of the checkout at `arg`, or of the working folder.
///
/// # Errors
/// The path does not exist, or the root or repo config does not load.
pub fn provider_config(
    env: &Env,
    git: &dyn Git,
    arg: Option<&str>,
) -> Result<ProviderConfig, String> {
    let given = arg.map(|part| absolute(&env.cwd, Path::new(part)));

    if let Some(missing) = given.as_ref().filter(|path| !path.exists()) {
        return Err(format!("no such path: {}", missing.display()));
    }

    // a folder inside a checkout means that checkout
    let top = given
        .filter(|path| path.is_dir())
        .and_then(|path| git.toplevel(&path))
        .and_then(|top| top.to_str().map(str::to_owned));
    let arg = top.as_deref().or(arg);
    let read = || {
        let layers = root_layers(env)?;
        let found = target(env, git, &layers, arg)?;
        let config = resolved(&layers, &found)?;
        let raw = std::fs::read_to_string(&found.file)
            .ok()
            .map(|text| parse_yaml(&text, &found.file.display().to_string()))
            .transpose()
            .map_err(|error| failure(&error))?;
        let overrides = provider_overrides(
            raw.as_ref(),
            found.repo.as_deref(),
            &layers,
            found.owner.as_deref(),
        );
        let dir = found
            .file
            .parent()
            .map_or_else(|| env.cwd.clone(), Path::to_path_buf);

        Ok(ProviderConfig {
            dir,
            config,
            overrides,
        })
    };

    read().map_err(|refusal: Refusal| refusal.to_string())
}

#[must_use]
pub fn root_file(env: &Env) -> PathBuf {
    env.root.join(ob_config::ROOT_CONFIG_FILE)
}

#[must_use]
pub fn failure(error: &ConfigError) -> Refusal {
    match error {
        ConfigError::Defer(why) => Refusal::of(format!("cannot judge this config: {why}")),
        ConfigError::Rejected(text) | ConfigError::Yaml(text) | ConfigError::Io(text) => {
            Refusal::of(text)
        }
    }
}

/// # Errors
/// The root config does not load.
pub fn root_layers(env: &Env) -> Result<RootLayers, Refusal> {
    load_root_layers(&root_file(env), env.vocabulary).map_err(|error| failure(&error))
}

/// # Errors
/// The config file does not load.
pub fn resolved(layers: &RootLayers, found: &Target) -> Result<Json, Refusal> {
    load_config_file(
        &found.file,
        found.repo.as_deref(),
        layers,
        found.owner.as_deref(),
    )
    .map_err(|error| failure(&error))
}
