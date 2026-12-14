//! Replays `test/fixtures/config-corpus.json`: the TypeScript parser's outcome for every case, which the Rust port must match.

use ob_config::{
    ConfigError, Options, get_config_value, parse_yaml, resolve_config, root_layers_from,
    validate_config,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const CORPUS: &str = include_str!("../../../test/fixtures/config-corpus.json");

/// What native code made of a case: the same shape the fixture records.
fn outcome(case: &Value) -> Result<Value, ConfigError> {
    let text = |key: &str| case[key].as_str().unwrap_or_default();
    let flag = |key: &str| case[key].as_bool().unwrap_or(false);

    match case["kind"].as_str().unwrap_or_default() {
        "repo" => validate_config(
            Some(&parse_yaml(text("yaml"), "f.yml")?),
            "f.yml",
            Options {
                partial: flag("partial"),
                root: flag("root"),
            },
        ),
        "root" => root_layers_from(Some(&parse_yaml(text("yaml"), "config.yml")?), "config.yml")
            .map(|l| l.to_json().clone()),
        "resolve" => {
            let layers =
                root_layers_from(Some(&parse_yaml(text("root"), "config.yml")?), "config.yml")?;
            let repo = case
                .get("repo")
                .and_then(Value::as_str)
                .map(|t| parse_yaml(t, "overbridge.yml"))
                .transpose()?;

            resolve_config(
                repo.as_ref(),
                case["repoName"].as_str(),
                "overbridge.yml",
                &layers,
                Some(case["owner"].as_str().unwrap_or("")),
            )
        }
        "get" => {
            let config = validate_config(
                Some(&parse_yaml(text("yaml"), "f.yml")?),
                "f.yml",
                Options::default(),
            )?;

            Ok(get_config_value(&config, text("key")).map_or_else(
                || json!({ "missing": true }),
                |value| json!({ "value": value }),
            ))
        }
        "invalid-yaml" => match parse_yaml(text("yaml"), "f.yml") {
            Ok(_) => Ok(json!("parsed")),
            Err(e) => Err(e),
        },
        other => Err(ConfigError::Rejected(format!(
            "unknown corpus kind {other}"
        ))),
    }
}

#[test]
fn native_matches_typescript_on_every_case() {
    let corpus: Vec<Value> = serde_json::from_str(CORPUS).expect("corpus is JSON");
    let mut failures: Vec<String> = Vec::new();
    let mut deferred = 0;

    for case in &corpus {
        let name = case["name"].as_str().unwrap_or_default();
        let expected = &case["expect"];
        let got = outcome(case);

        match (
            got,
            expected.get("ok"),
            expected.get("err").and_then(Value::as_str),
        ) {
            (Err(ConfigError::Defer(_)), None, Some(_)) => deferred += 1,
            (Err(ConfigError::Defer(why)), Some(_), _) if why.starts_with("YAML:") => deferred += 1,
            (Err(ConfigError::Defer(why)), _, _) => failures.push(format!(
                "{name}: deferred ({why}) but TypeScript accepts it"
            )),
            (Err(ConfigError::Yaml(_)), None, Some(_)) => {}
            (Ok(got), Some(want), _) if &got == want => {}
            (Err(ConfigError::Rejected(got)), None, Some(want)) if got == want => {}
            (got, _, _) => failures.push(format!("{name}:\n  want {expected}\n  got  {got:?}")),
        }
    }

    println!("{} cases, {deferred} deferred to TypeScript", corpus.len());
    assert_eq!(
        failures.len(),
        0,
        "{} of {} cases differ:\n{}",
        failures.len(),
        corpus.len(),
        failures
            .iter()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
