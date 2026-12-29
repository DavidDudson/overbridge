use std::io;
use std::path::Path;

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
    Ok(logs
        .into_iter()
        .chain(timeouts)
        .map(|key| step(&key, "config.yml"))
        .collect())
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
