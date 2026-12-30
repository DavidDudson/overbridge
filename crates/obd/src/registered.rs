//! The registered repos for the Settings screen: what is read beside `config settings`, and the drop it saves.

use ob_fs::{LockPolicy, StateLock, SystemPace};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use ob_fs::read_json;
use ob_proto::state::State;
use serde_json::Value;

const REGISTRY: &str = "repos.toml";

/// By repo name, the workspaces that claim it or hold a worktree of it.
fn holders(
    root: &Path,
    meta: &Path,
    repos: &[String],
) -> Result<BTreeMap<String, Vec<String>>, String> {
    let state =
        read_json::<State>(&meta.join("state.json")).map_err(|why| format!("state.json: {why}"))?;
    let workspaces = state.map_or_default(|state| state.workspaces);

    Ok(repos
        .iter()
        .map(|repo| {
            let held = workspaces
                .iter()
                .filter(|(ws, work)| {
                    work.repos.contains_key(repo) || root.join(ws).join(repo).is_dir()
                })
                .map(|(ws, _)| ws.clone())
                .collect();

            (repo.clone(), held)
        })
        .collect())
}

/// What `GET /view/settings` knows of each registered repo besides its settings.
pub(crate) fn input(root: &Path, meta: &Path) -> Result<ob_view::settings_view::Input, String> {
    let registry = ob_view::read::registry(root);
    let names: Vec<String> = registry.keys().cloned().collect();
    let workspaces = holders(root, meta, &names)?;
    let ci = read_json::<Value>(&meta.join("main-ci.json"))
        .ok()
        .flatten()
        .unwrap_or_default();
    let listed = |key: &str| ci.get(key).and_then(Value::as_array).into_iter().flatten();
    let seen: BTreeSet<String> = listed("repos")
        .chain(listed("others"))
        .filter_map(|row| row.get("repo"))
        .chain(listed("bare"))
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let moved = ci
        .get("moved")
        .and_then(|moved| serde_json::from_value(moved.clone()).ok())
        .unwrap_or_default();

    Ok(ob_view::settings_view::Input {
        registry,
        seen,
        moved,
        workspaces,
        ..ob_view::settings_view::Input::default()
    })
}

/// Whether `line` opens the table of repo `name`, or one inside it.
fn opens(line: &str, name: &str) -> bool {
    [format!("repos.{name}"), format!("repos.\"{name}\"")]
        .iter()
        .any(|table| {
            line.trim()
                .strip_prefix('[')
                .and_then(|rest| rest.strip_prefix(table.as_str()))
                .is_some_and(|rest| rest.starts_with(']') || rest.starts_with('.'))
        })
}

/// `text` without the tables of `names`, every other line as it was, comments above a kept table included.
fn without(text: &str, names: &BTreeSet<&str>) -> Result<String, String> {
    let (mut kept, held, _) = text.split_inclusive('\n').fold(
        (String::new(), String::new(), false),
        |(mut kept, mut held, mut dropping), line| {
            let trimmed = line.trim_start();

            if trimmed.starts_with('[') {
                dropping = names.iter().any(|name| opens(line, name));
                if !dropping {
                    kept.push_str(&held);
                }
                held.clear();
            }
            if !dropping {
                kept.push_str(line);
            } else if trimmed.starts_with('#') || (trimmed.is_empty() && !held.is_empty()) {
                held.push_str(line);
            } else {
                held.clear();
            }

            (kept, held, dropping)
        },
    );
    kept.push_str(&held);
    let by_hand = || format!("{REGISTRY} could not be rewritten safely: edit it by hand");
    let mut wanted: toml::Table = text.parse().map_err(|why| format!("{REGISTRY}: {why}"))?;

    if let Some(repos) = wanted.get_mut("repos").and_then(toml::Value::as_table_mut) {
        repos.retain(|name, _| !names.contains(name));
    }
    let mut got: toml::Table = kept.parse().ok().ok_or_else(by_hand)?;
    // dropping the last repo leaves no `repos` table at all
    for table in [&mut wanted, &mut got] {
        if table
            .get("repos")
            .and_then(toml::Value::as_table)
            .is_some_and(toml::Table::is_empty)
        {
            table.remove("repos");
        }
    }

    (wanted == got).then_some(kept).ok_or_else(by_hand)
}

/// The `repos.toml` a save writes for `drops`: each a repo and the workspaces the person was told hold it.
///
/// # Errors
/// A repo that is not registered, one a workspace the person was not told of holds, or a file this cannot rewrite.
pub(crate) fn dropped(
    root: &Path,
    meta: &Path,
    drops: &BTreeMap<String, Vec<String>>,
) -> Result<String, String> {
    let text =
        std::fs::read_to_string(root.join(REGISTRY)).map_err(|why| format!("{REGISTRY}: {why}"))?;
    let registry = ob_view::read::registry(root);
    let names: Vec<String> = drops.keys().cloned().collect();

    for (repo, held) in holders(root, meta, &names)? {
        if !registry.contains_key(&repo) {
            return Err(format!("{repo} is not a registered repo"));
        }
        let told = drops.get(&repo).map_or_default(Vec::as_slice);
        let untold: Vec<&str> = held
            .iter()
            .filter(|ws| !told.contains(ws))
            .map(String::as_str)
            .collect();

        if !untold.is_empty() {
            return Err(format!(
                "{repo} is used by {}: drop it again to confirm",
                untold.join(", ")
            ));
        }
    }

    without(&text, &drops.keys().map(String::as_str).collect())
}

/// Drops `drops` from `repos.toml` under the lock `repo add` takes.
///
/// # Errors
/// As [`dropped`], or a lock or write that fails.
pub(crate) fn write(
    root: &Path,
    meta: &Path,
    drops: &BTreeMap<String, Vec<String>>,
) -> Result<(), String> {
    let _lock = StateLock::acquire(
        &root.join(format!("{REGISTRY}.lock")),
        LockPolicy::default(),
        &SystemPace,
    )
    .map_err(|why| why.to_string())?;
    let text = dropped(root, meta, drops)?;

    ob_fs::write_shared(&root.join(REGISTRY), text.as_bytes()).map_err(|why| why.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &str = "# mine\n[repos.web]\nurl = \"u\"\n\n[repos.web-old]\nurl = \"o\"\n";

    fn root(state: &str) -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("tempdir");
        std::fs::write(root.path().join(REGISTRY), TWO).expect("repos");
        std::fs::write(root.path().join("state.json"), state).expect("state");

        root
    }

    const HELD: &str = r#"{"version":1,"workspaces":{"w1":{"repos":{"web":{"branch":"a"}}}}}"#;

    #[rstest::rstest]
    #[case::told(&["w1"], Ok("# mine\n[repos.web-old]\nurl = \"o\"\n"))]
    #[case::not_told(&[], Err("web is used by w1: drop it again to confirm"))]
    fn a_held_repo_is_dropped_only_by_a_person_told_who_holds_it(
        #[case] told: &[&str],
        #[case] want: Result<&str, &str>,
    ) {
        let root = root(HELD);
        let told = told.iter().map(|ws| (*ws).to_owned()).collect();

        let got = dropped(
            root.path(),
            root.path(),
            &BTreeMap::from([("web".to_owned(), told)]),
        );

        assert_eq!(got.as_deref().map_err(String::as_str), want);
    }

    #[test]
    fn a_comment_above_a_kept_table_survives_the_drop_before_it() {
        let text = "[repos.web]\nurl = \"u\"\n\n# the old one\n\n[repos.old]\nurl = \"o\"\n";

        let got = without(text, &BTreeSet::from(["web"]));

        assert_eq!(
            got,
            Ok("# the old one\n\n[repos.old]\nurl = \"o\"\n".to_owned())
        );
    }

    #[test]
    fn an_unregistered_repo_is_not_dropped() {
        let root = root(r#"{"version":1,"workspaces":{}}"#);

        let got = dropped(
            root.path(),
            root.path(),
            &BTreeMap::from([("gone".to_owned(), Vec::new())]),
        );

        assert_eq!(got, Err("gone is not a registered repo".to_owned()));
    }
}
