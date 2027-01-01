//! The one config lookup other commands share: the resolved value of a key as the text `config get` prints.

use std::path::Path;

use ob_config::{Overrides, get_config_value, load_config_file, load_root_layers, render_value};
use serde_json::Value;

use ob_env::env::{Env, absolute, repo_of};
use ob_git::worktree::Git;

/// The value of `key` as the text `String(value)` or `JSON.stringify` gives, for the config of `path` (default: the git root of the working folder).
///
/// The outer None is no answer (an error, a registry this cannot judge, a value whose JavaScript spelling differs from Rust's); the inner None is an unset key.
pub fn lookup(env: &Env, git: &dyn Git, key: &str, path: Option<&str>) -> Option<Option<String>> {
    let config = resolve(env, git, path)?;

    Some(get_config_value(&config, key).map(|value| render_value(&value)))
}

/// The resolved config of `path` (default: the git root of the working folder): the repo file under the root's layers.
///
/// None when the file or the root layers cannot be read or judged here.
pub fn resolve(env: &Env, git: &dyn Git, path: Option<&str>) -> Option<Value> {
    let given = path.map_or_else(
        || git.toplevel(&env.cwd).unwrap_or_else(|| env.cwd.clone()),
        |part| absolute(&env.cwd, Path::new(part)),
    );
    let is_file = given.is_file();
    let (file, folder) = if is_file {
        (given.clone(), given.parent()?.to_path_buf())
    } else {
        (given.join("overbridge.yml"), given)
    };
    let repo = repo_of(&env.root, &folder);
    let layers = load_root_layers(&env.root.join("config.yml"), env.vocabulary).ok()?;

    // an owner layer applies by the repo's registered remote, which lives in repos.toml
    let owner = match repo.as_deref() {
        Some(name) => ob_env::repos::owner_of(env, layers.to_json(), name)?,
        None => None,
    };

    let mut config = load_config_file(&file, repo.as_deref(), &layers, owner.as_deref()).ok()?;
    let ws = folder
        .strip_prefix(&env.root)
        .ok()
        .and_then(|under| under.components().next())
        .and_then(|first| first.as_os_str().to_str());
    Overrides::read(&env.root, ws).ok()?.apply(&mut config);

    Some(config)
}
