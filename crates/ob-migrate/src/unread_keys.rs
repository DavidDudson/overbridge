use serde_json::Value;

use crate::{Change, MigrateError, Paths};

const TIMEOUTS: [&str; 4] = ["pass-seconds", "job-seconds", "gh-seconds", "query-seconds"];

pub(crate) fn plan(paths: &Paths) -> Result<Vec<Change>, MigrateError> {
    let config: Value = std::fs::read_to_string(paths.root.join("config.yml"))
        .ok()
        .and_then(|text| serde_saphyr::from_str(&text).ok())
        .unwrap_or_default();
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
    let found: Vec<String> = logs
        .into_iter()
        .chain(timeouts)
        .chain(browser(&config))
        .collect();

    Ok(found
        .into_iter()
        .map(|key| Change::Manual {
            step: format!("remove `{key}` from config.yml and any overbridge.yml that sets it"),
        })
        .collect())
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
