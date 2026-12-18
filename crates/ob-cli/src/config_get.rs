//! `overbridge config get <key> [path]`: one resolved config value.

use std::path::Path;

use ob_config::{get_config_value, load_config_file, load_root_layers};
use serde_json::Value;

use crate::env::{Env, absolute, repo_of};
use crate::git::Git;

/// The value text TypeScript prints, or None to leave it to TypeScript (an unset key, an error, a registry it cannot judge, a value
/// whose JavaScript spelling differs from Rust's).
pub fn get(env: &Env, git: &dyn Git, args: &[&str]) -> Option<String> {
    let (key, path) = match args {
        [key] if !key.is_empty() => (*key, None),
        [key, path] if !key.is_empty() => (*key, Some(*path)),
        _ => return None,
    };

    Some(format!("{}\n", lookup(env, git, key, path)??))
}

/// The value of `key` as the text `String(value)` or `JSON.stringify` gives, for the config of `path` (default: the git root of the working folder).
///
/// The outer None leaves the answer to TypeScript (an error, a registry this cannot judge, a value whose JavaScript spelling differs from Rust's); the inner None is an unset key.
pub fn lookup(env: &Env, git: &dyn Git, key: &str, path: Option<&str>) -> Option<Option<String>> {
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
    let layers = load_root_layers(&env.root.join("config.yml")).ok()?;

    // an owner layer applies by the repo's registered remote, which lives in repos.toml
    let owner = match repo.as_deref() {
        Some(name) => crate::repos::owner_of(env, &layers, name)?,
        None => None,
    };
    let config = load_config_file(&file, repo.as_deref(), &layers, owner.as_deref()).ok()?;

    match get_config_value(&config, key) {
        None => Some(None),
        Some(value) => Some(Some(render(&value)?)),
    }
}

/// `String(value)` for a scalar, `JSON.stringify` for an array or mapping; None when JavaScript would spell it differently.
fn render(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(_) | Value::Object(_) => js_safe(value).then(|| value.to_string()),
        Value::Number(_) | Value::Bool(_) | Value::Null => {
            js_safe(value).then(|| value.to_string())
        }
    }
}

/// Whether `serde_json` and JavaScript print this value the same: no float, and no key JavaScript would reorder.
fn js_safe(value: &Value) -> bool {
    match value {
        Value::Number(count) => count.is_i64() || count.is_u64(),
        Value::Array(arg) => arg.iter().all(js_safe),
        Value::Object(obj) => obj
            .iter()
            .all(|(kind, value)| !is_index(kind) && js_safe(value)),
        Value::Null | Value::Bool(_) | Value::String(_) => true,
    }
}

/// A key JavaScript treats as an array index, so it moves ahead of the others in an object.
fn is_index(kind: &str) -> bool {
    !kind.is_empty()
        && kind.bytes().all(|byte| byte.is_ascii_digit())
        && (kind == "0" || !kind.starts_with('0'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Cli;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn project(config: &str) -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let repo = root.join("ws").join("app");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("overbridge.yml"), config).unwrap();
        let env = Env {
            root,
            cwd: repo,
            name: Some("ws".to_owned()),
        };

        (dir, env)
    }

    #[test]
    fn a_string_prints_bare_and_a_mapping_as_compact_json() {
        let (_d, env) = project("version: 1\ncommands:\n  test: just test\n  lint: just lint\n");
        let cwd = env.cwd.to_string_lossy().into_owned();

        assert_eq!(
            get(&env, &Cli, &["commands.test", &cwd]),
            Some("just test\n".to_owned())
        );
        assert_eq!(
            get(&env, &Cli, &["commands", &cwd]),
            Some("{\"lint\":\"just lint\",\"test\":\"just test\"}\n".to_owned())
        );
    }

    #[test]
    fn an_unset_key_is_left_to_typescript_to_report() {
        let (_d, env) = project("version: 1\n");
        let cwd = env.cwd.to_string_lossy().into_owned();

        assert_eq!(get(&env, &Cli, &["commands.nope", &cwd]), None);
    }

    #[test]
    fn a_root_owner_layer_without_a_registered_owner_leaves_the_key_unset() {
        let (_d, env) = project("version: 1\n");
        std::fs::write(
            env.root.join("config.yml"),
            "version: 1\nowners:\n  acme:\n    commands:\n      test: x\n",
        )
        .unwrap();
        let cwd = env.cwd.to_string_lossy().into_owned();

        assert_eq!(get(&env, &Cli, &["commands.test", &cwd]), None);
    }

    #[test]
    fn values_javascript_spells_differently_are_not_judged() {
        assert_eq!(render(&json!(2.0)), None);
        assert_eq!(render(&json!({ "2": 1, "a": 2 })), None);
        assert_eq!(
            render(&json!([1, true, null])),
            Some("[1,true,null]".to_owned())
        );
    }
}
