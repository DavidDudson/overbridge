//! The machine reads against real files: state, the top cache, a repo config, an app record and the PR view file.

#![cfg(test)]
use std::fs;
use std::path::Path;

use ob_cli::Env;
use ob_top_cmd::Snapshot;
use ob_top_run::{System, workspace_scope};
use pretty_assertions::assert_eq;
use serde_json::json;

fn put(file: &Path, text: &str) {
    fs::create_dir_all(file.parent().expect("a parent")).expect("folder");
    fs::write(file, text).expect("file");
}

fn fixture(root: &Path) {
    put(
        &root.join("config.yml"),
        "repos:\n  api:\n    buttons:\n      - id: deploy\n        label: Deploy\n        run: echo hi\n        side: right\n      - id: waits\n        label: Waits\n        status: echo x\n",
    );
    put(
        &root.join(".overbridge/state.json"),
        r#"{"version":1,"workspaces":{"w1":{"repos":{"api":{"branch":"feat/12-dark","pr":7}}}}}"#,
    );
    put(
        &root.join(".overbridge/top/w1.json"),
        r#"{"headline":"12 Add dark mode","links":[],"at":1}"#,
    );
    put(&root.join(".overbridge/pr-view/w1/api.pr7.json"), "{}");
    put(
        &root.join("w1/api/overbridge.yml"),
        "ide: zed\nproject-management:\n  name: github\n  project: o/r\napps:\n  - id: web\n    label: Web\n    dir: .\n    start: sleep 100\n    ports: [4100]\n",
    );
    put(
        &root.join("w1/.overbridge/apps/api/web.json"),
        &format!(
            r#"{{"pid":{},"port":4100,"startedAtMs":1}}"#,
            std::process::id()
        ),
    );
}

#[test]
fn a_workspace_is_read_from_its_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = fs::canonicalize(dir.path()).expect("root");

    fixture(&root);
    let env = Env {
        root: root.clone(),
        cwd: root.clone(),
        name: None,
    };
    let scope = workspace_scope(&env, "w1");
    let sys = System::new(&env, &|ws| ws == "w1");
    let got = sys.snapshot("w1", &scope);
    let at = root.display();
    let want: Snapshot = serde_json::from_value(json!({
        "ws": "w1",
        "dir": format!("{at}/w1"),
        "headline": "12 Add dark mode",
        "title": "Add dark mode",
        "ide": "zed",
        "cleanup": true,
        "usage": "server not sampling",
        "apps": [{"repo": "api", "id": "web", "label": "Web", "status": "running", "available": true, "port": 4100, "url": "http://localhost:4100"}],
        "custom": [{
            "repo": "api", "id": "deploy", "label": "Deploy", "side": "right", "run": true,
            "env": {
                "OVERBRIDGE_NAME": "w1", "OVERBRIDGE_REPO": "api", "OVERBRIDGE_BRANCH": "feat/12-dark", "OVERBRIDGE_PR": "7",
                "OVERBRIDGE_ITEM": "12", "OVERBRIDGE_PR_JSON": format!("{at}/.overbridge/pr-view/w1/api.pr7.json")
            }
        }]
    }))
    .expect("snapshot");

    assert_eq!(got, want);
}

#[test]
fn a_repo_whose_config_cannot_be_read_is_reported_on_the_message_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = fs::canonicalize(dir.path()).expect("root");

    fixture(&root);
    put(&root.join("w1/api/overbridge.yml"), "buttons: 3\n");
    let env = Env {
        root: root.clone(),
        cwd: root,
        name: None,
    };
    let got = System::new(&env, &|_| false).snapshot("w1", &workspace_scope(&env, "w1"));
    let message = got.message.expect("a message");

    assert_eq!(message.starts_with("api: "), true, "{message}");
    assert_eq!(got.custom.len(), 0);
}
