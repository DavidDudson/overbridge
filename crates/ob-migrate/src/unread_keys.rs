use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{Change, MigrateError, Paths};

const TIMEOUTS: [&str; 4] = ["pass-seconds", "job-seconds", "gh-seconds", "query-seconds"];

pub(crate) fn plan(paths: &Paths) -> Result<Vec<Change>, MigrateError> {
    let config = read(&paths.root.join("config.yml"))?;
    let logs = config.get("logs").map(|_| "logs".to_owned());
    let timeouts = TIMEOUTS
        .iter()
        .filter(|key| {
            config
                .get("timeouts")
                .and_then(|set| set.get(**key))
                .is_some()
        })
        .map(|key| format!("timeouts.{key}"));
    let root = logs
        .into_iter()
        .chain(timeouts)
        .chain(browser(&config))
        .map(|key| step(&key, "config.yml"));
    let repos = repo_files(&paths.root)
        .into_iter()
        .map(|file| {
            let name = file.strip_prefix(&paths.root).unwrap_or(&file);
            let found = browser(&read(&file)?);

            Ok(found
                .iter()
                .map(|key| step(key, &name.display().to_string()))
                .collect::<Vec<_>>())
        })
        .collect::<Result<Vec<_>, MigrateError>>()?;

    Ok(root.chain(repos.into_iter().flatten()).collect())
}

fn step(key: &str, file: &str) -> Change {
    Change::Manual {
        step: format!("remove `{key}` from {file}"),
    }
}

fn read(path: &Path) -> Result<Value, MigrateError> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_saphyr::from_str(&text)
            .map_err(|why| MigrateError::Plan(format!("{}: {why}", path.display()))),
        Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(Value::Null),
        Err(why) => Err(MigrateError::io(path)(why)),
    }
}

/// The `overbridge.yml` of each checked-out repo, `<root>/<workspace>/<repo>`.
fn repo_files(root: &Path) -> Vec<PathBuf> {
    let dirs = |path: &Path| {
        std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .collect::<Vec<_>>()
    };
    let mut files: Vec<PathBuf> = dirs(root)
        .iter()
        .flat_map(|workspace| dirs(workspace))
        .map(|repo| repo.join("overbridge.yml"))
        .filter(|file| file.is_file())
        .collect();
    files.sort();

    files
}

fn browser(value: &Value) -> Vec<String> {
    let Some(map) = value.as_object() else {
        return Vec::new();
    };
    let own = map.get("browser").into_iter().flat_map(|set| {
        let auto = set.get("mode").and_then(Value::as_str) == Some("auto");
        let idle = set.get("idle-close-minutes").is_some();

        auto.then(|| "browser.mode: auto".to_owned())
            .into_iter()
            .chain(idle.then(|| "browser.idle-close-minutes".to_owned()))
    });

    own.chain(map.values().flat_map(browser)).collect()
}
