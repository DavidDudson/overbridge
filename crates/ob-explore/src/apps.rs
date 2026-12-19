//! Stopping the apps of the repo the list leaves (`stopExploreApps` in `src/explore-run.ts`).

use std::path::Path;

use ob_apps::{Found, System, apps_dir, kill_recorded, stop_app, stoppable_of};
use ob_config::{ConfigError, load_config_file, load_root_layers};

use crate::panes::{EXPLORE_TAB, explore_dir};

/// The ids a repo has a record for.
fn record_ids(root: &Path, repo: &str) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(apps_dir(root, EXPLORE_TAB, repo))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .map(str::to_owned)
        })
        .collect();

    ids.sort();

    ids
}

fn configured(root: &Path, repo: &str) -> Result<Vec<ob_apps::Spec>, ConfigError> {
    let layers = load_root_layers(&root.join("config.yml"))?;
    let dir = explore_dir(root, repo);
    let config = load_config_file(&dir.join("overbridge.yml"), Some(repo), &layers, None)?;

    Ok(stoppable_of(&config))
}

/// Stop every explore app of `repo`, so a repo you have left holds no pool port. Returns what failed, for the panel.
pub(crate) fn stop_explore_apps(root: &Path, repo: &str) -> Option<String> {
    let host = System;
    let specs = match configured(root, repo) {
        Ok(specs) => specs,
        Err(reason) => {
            for id in record_ids(root, repo) {
                kill_recorded(&host, root, EXPLORE_TAB, repo, &id);
            }

            return Some(format!(
                "{repo}'s config did not load ({reason}), so its apps were killed without their stop commands"
            ));
        }
    };
    let dir = explore_dir(root, repo);
    let failed: Vec<String> = specs
        .iter()
        .filter_map(|spec| {
            let found = Found {
                repo: repo.to_owned(),
                dir: dir.clone(),
                spec: spec.clone(),
            };

            stop_app(&host, root, EXPLORE_TAB, &found)
                .err()
                .map(|error| format!("{} ({error})", spec.id))
        })
        .collect();

    // a sync can drop an app from the config while it runs; its record still names the process to stop
    for id in record_ids(root, repo)
        .into_iter()
        .filter(|id| !specs.iter().any(|spec| &spec.id == id))
    {
        kill_recorded(&host, root, EXPLORE_TAB, repo, &id);
    }

    (!failed.is_empty()).then(|| format!("could not stop {repo}'s {}", failed.join(", ")))
}
