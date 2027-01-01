#![cfg(test)]

use std::collections::BTreeMap;

use ob_top_cmd::{Failure, Project, Snapshot};
use ob_top_run::{
    ButtonSpec, ButtonState, Cache, CustomButton, EditorEnv, Reads, RepoAt, RepoRead, Scope,
    custom_button_for, snapshot,
};
use pretty_assertions::assert_eq;
use serde_json::Value;

fn golden() -> Value {
    serde_json::from_str(include_str!("golden/snapshot.json")).expect("the golden is JSON")
}

/// What the TypeScript reads answered for one fixture.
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
    env: EditorEnv,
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
                env: EditorEnv {
                    ide: named("OVERBRIDGE_IDE"),
                    ide_editor: named("IDE_EDITOR"),
                    editor: named("EDITOR"),
                    next_major: false,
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
        let got = snapshot(&case.ws, &case.scope, &case.cache, &case.reads, &case.env);
        // the TypeScript listed no projects
        let got = Snapshot {
            projects: Vec::new(),
            ..got
        };

        assert_eq!(got, want, "case {}", case.raw["name"]);
    }
}

#[test]
fn each_repo_is_listed_with_its_own_ide_else_the_environments() {
    let scope: Scope = serde_json::from_value(serde_json::json!({"dir": "/w1", "repos": [
        {"repo": "api", "dir": "/w1/api", "claim": {}},
        {"repo": "web", "dir": "/w1/web", "claim": {}},
        {"repo": "gone", "dir": "/w1/gone", "claim": {}}
    ]}))
    .expect("scope");
    let read =
        |ide: Value| serde_json::json!({"ide": ide, "item_id": "", "buttons": [], "apps": []});
    let reads = Recorded {
        repos: BTreeMap::from([
            ("api".to_owned(), read("vscode".into())),
            ("web".to_owned(), read(Value::Null)),
        ]),
        pr_json: BTreeMap::new(),
    };
    let env = EditorEnv {
        ide_editor: Some("idea".to_owned()),
        ..EditorEnv::default()
    };
    let terminal_only = EditorEnv {
        editor: Some("vim".to_owned()),
        ..EditorEnv::default()
    };
    let want: Vec<Project> = serde_json::from_value(serde_json::json!([
        {"repo": "api", "dir": "/w1/api", "ide": "vscode", "editor": null},
        {"repo": "web", "dir": "/w1/web", "ide": null, "editor": "idea"},
        {"repo": "gone", "dir": "/w1/gone", "ide": null, "editor": "idea"}
    ]))
    .expect("projects");

    let got = snapshot("w1", &scope, &Cache::default(), &reads, &env);

    assert_eq!(got.projects, want);
    let got = snapshot("w1", &scope, &Cache::default(), &reads, &terminal_only);
    assert!(got.projects.iter().all(|project| project.editor.is_none()));
}

#[test]
fn the_next_major_release_stops_editor_naming_the_ide() {
    let mut case = cases().swap_remove(0);
    case.scope.repos.clear();

    let named = [false, true].map(|next_major| {
        let env = EditorEnv {
            editor: Some("vim".to_owned()),
            next_major,
            ..EditorEnv::default()
        };

        snapshot(&case.ws, &case.scope, &case.cache, &case.reads, &env).editor
    });

    assert_eq!(named, [Some("vim".to_owned()), None]);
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
