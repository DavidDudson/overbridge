//! The snapshot, the button lookup and the usage title against what the TypeScript made of the same
//! fixtures before they were removed (recorded from the TypeScript).

#![cfg(test)]

use std::collections::BTreeMap;

use ob_top_cmd::{Failure, Snapshot};
use ob_top_run::{
    ButtonSpec, ButtonState, Cache, CustomButton, EditorEnv, Extras, Reads, RepoAt, RepoRead,
    Scope, custom_button_for, fresh, parse_usage, snapshot, usage_title,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn golden() -> Value {
    serde_json::from_str(include_str!("golden/snapshot.json")).expect("the golden is JSON")
}

/// The answers the TypeScript's reads gave for one fixture.
struct Recorded {
    repos: BTreeMap<String, Value>,
    pr_json: BTreeMap<String, String>,
}

impl Reads for Recorded {
    fn repo(&self, _ws: &str, at: &RepoAt) -> Result<RepoRead, Failure> {
        let raw = self
            .repos
            .get(&at.repo)
            .ok_or_else(|| Failure("unrecorded repo".to_owned()))?;

        raw.get("error").and_then(Value::as_str).map_or_else(
            || serde_json::from_value(raw.clone()).map_err(|fault| Failure(fault.to_string())),
            |why| Err(Failure(why.to_owned())),
        )
    }

    fn pr_json(&self, _ws: &str, repo: &str, _pr: u64) -> Option<String> {
        self.pr_json.get(repo).cloned()
    }
}

fn map_of<T: serde::de::DeserializeOwned>(raw: &Value) -> BTreeMap<String, T> {
    serde_json::from_value(raw.clone()).expect("a map")
}

struct Case {
    ws: String,
    scope: Scope,
    cache: Cache,
    reads: Recorded,
    extras: Extras,
    raw: Value,
}

fn cases() -> Vec<Case> {
    golden()["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .map(|raw| {
            let inputs = &raw["inputs"];
            let env = raw["env"].as_object().expect("env");
            let named = |key: &str| env.get(key).and_then(Value::as_str).map(str::to_owned);

            Case {
                ws: raw["ws"].as_str().expect("ws").to_owned(),
                scope: serde_json::from_value(raw["scope"].clone()).expect("scope"),
                cache: if inputs["cache"].is_null() {
                    Cache::default()
                } else {
                    serde_json::from_value(inputs["cache"].clone()).expect("cache")
                },
                reads: Recorded {
                    repos: map_of(&inputs["repos"]),
                    pr_json: map_of(&inputs["pr_json"]),
                },
                extras: Extras {
                    usage: inputs["usage"].as_str().map(str::to_owned),
                    cleanup: inputs["cleanup"].as_bool().expect("cleanup"),
                    env: EditorEnv {
                        ide: named("OVERBRIDGE_IDE"),
                        editor: named("EDITOR"),
                    },
                },
                raw: raw.clone(),
            }
        })
        .collect()
}

#[test]
fn the_snapshot_matches_what_the_typescript_drew() {
    for case in cases() {
        let want: Snapshot =
            serde_json::from_value(case.raw["expected"].clone()).expect("expected snapshot");
        let got = snapshot(
            &case.ws,
            &case.scope,
            &case.cache,
            &case.reads,
            &case.extras,
        );

        assert_eq!(got, want, "case {}", case.raw["name"]);
    }
}

#[test]
fn a_button_resolves_as_the_typescript_resolved_it() {
    let mut checked = 0;

    for case in cases() {
        for ask in case.raw["buttons"].as_array().expect("buttons") {
            let (repo, id) = (
                ask["repo"].as_str().expect("repo"),
                ask["id"].as_str().expect("id"),
            );
            let found = &ask["expected"];
            let want = (!found.is_null()).then(|| CustomButton {
                repo: found["repo"].as_str().expect("repo").to_owned(),
                spec: serde_json::from_value::<ButtonSpec>(found["spec"].clone()).expect("spec"),
                dir: found["dir"].as_str().expect("dir").to_owned(),
                env: serde_json::from_value(found["env"].clone()).expect("env"),
                state: (!found["state"].is_null()).then(|| {
                    serde_json::from_value::<ButtonState>(found["state"].clone()).expect("state")
                }),
            });

            assert_eq!(
                custom_button_for(&case.ws, &case.scope, &case.cache, &case.reads, (repo, id)),
                want,
                "case {} button {repo}/{id}",
                case.raw["name"]
            );
            checked += 1;
        }
    }

    assert_eq!(checked, 47);
}

#[test]
fn the_usage_title_matches_the_typescript() {
    for case in golden()["usageTitles"].as_array().expect("usage cases") {
        let sample = parse_usage(&case["snapshot"]);

        assert_eq!(
            usage_title(sample.as_ref(), case["ws"].as_str().expect("ws")),
            case["expected"].as_str().expect("expected"),
            "case {case}"
        );
    }
}

#[test]
fn a_sample_is_shown_only_while_it_is_recent() {
    let golden = golden();
    let max = golden["maxAgeMs"].as_f64().expect("max age");

    assert_eq!(max.to_bits(), ob_top_run::MAX_AGE_MS.to_bits());

    for case in golden["fresh"].as_array().expect("fresh cases") {
        let sample = parse_usage(&json!({"at": 1_000_000, "groups": [], "cpuSeconds": {}}));
        let now = 1_000_000.0 + case["age_ms"].as_f64().expect("age");

        assert_eq!(
            fresh(sample, now).is_some(),
            case["fresh"].as_bool().expect("fresh"),
            "case {case}"
        );
    }
}
