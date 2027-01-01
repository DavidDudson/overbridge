//! Replays `test/fixtures/config-corpus.json`: the expected outcome for every case.

use ob_config::{
    ConfigError, Options, get_config_value, parse_yaml, resolve_config, root_layers_from,
    validate_config,
};
use ob_provider::Registry;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const PROVIDERS: Registry =
    ob_provider::registry![ob_provider_typescript::PROVIDER, ob_provider_nx::PROVIDER];

const CORPUS: &str = include_str!("../../../test/fixtures/config-corpus.json");

/// The shape the fixture records.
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
        "root" => root_layers_from(
            Some(&parse_yaml(text("yaml"), "config.yml")?),
            "config.yml",
            ob_provider_all::PROVIDERS.vocabulary(),
        )
        .map(|line| {
            line.with_require_check(&PROVIDERS.require_check())
                .to_json()
                .clone()
        }),
        "resolve" => {
            let layers = root_layers_from(
                Some(&parse_yaml(text("root"), "config.yml")?),
                "config.yml",
                ob_provider_all::PROVIDERS.vocabulary(),
            )?;
            let repo = case
                .get("repo")
                .and_then(Value::as_str)
                .map(|item| parse_yaml(item, "overbridge.yml"))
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
            Err(err) => Err(err),
        },
        other => Err(ConfigError::Rejected(format!(
            "unknown corpus kind {other}"
        ))),
    }
}

/// A new deferral must be named here on purpose.
const DEFERRED: [&str; 9] = [
    "root: ci gates bad regex",
    "partial root: ci gates bad regex",
    "watch bad",
    "guard deny bad",
    "guard deny inline flag",
    "guard deny posix class",
    "guard deny text anchor",
    "scalar: infinity",
    "scalar: two documents",
];

#[test]
fn native_matches_typescript_on_every_case() {
    let corpus: Vec<Value> = serde_json::from_str(CORPUS).expect("corpus is JSON");
    let mut failures: Vec<String> = Vec::new();
    let mut deferred: Vec<String> = Vec::new();

    for case in &corpus {
        let name = case["name"].as_str().unwrap_or_default();
        let expected = &case["expect"];
        let got = outcome(case);

        match (
            got,
            expected.get("ok"),
            expected.get("err").and_then(Value::as_str),
        ) {
            (Err(ConfigError::Defer(_)), _, _) => deferred.push(name.to_owned()),
            // YAML parsers word syntax errors differently, so only the "file: invalid YAML:" prefix is compared.
            (Err(ConfigError::Yaml(got)), None, Some(want))
                if want.contains(": invalid YAML:") && got.contains(": invalid YAML:") => {}
            (Ok(got), Some(want), _) if &got == want => {}
            (Err(ConfigError::Rejected(got)), None, Some(want)) if got == want => {}
            (got, _, _) => failures.push(format!("{name}:\n  want {expected}\n  got  {got:?}")),
        }
    }

    println!(
        "{} cases, {} deferred to TypeScript: {deferred:?}",
        corpus.len(),
        deferred.len()
    );
    assert_eq!(
        deferred, DEFERRED,
        "the cases native code leaves to TypeScript changed"
    );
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
