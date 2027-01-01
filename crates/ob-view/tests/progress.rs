use std::fs;
use std::path::Path;

use ob_proto::gui::StateProgress;
use ob_testkit::temp_dir;
use ob_view::read::{Probe, Settings, Tops, view_with};
use ob_view::worklist::Facts;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const NOW: u64 = 1_760_000_000_000;

type Res = Result<(), String>;

/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

fn put(meta: &Path, rel: &str, body: &Value) -> Res {
    let file = meta.join(rel);

    fs::create_dir_all(file.parent().ok_or("no parent")?).map_err(|err| err.to_string())?;
    fs::write(&file, body.to_string()).map_err(|err| err.to_string())
}

fn link(number: u64, status: &str, pr: &Value) -> Value {
    let mut fields =
        json!({"repo": "r", "number": number, "title": "t", "draft": false, "stack": []});

    if let (Some(base), Some(more)) = (fields.as_object_mut(), pr.as_object()) {
        base.extend(more.clone());
    }

    json!({"label": format!("#{number}"), "url": "u", "status": status, "pr": fields})
}

fn top_cache(links: &[Value], merged: &Value) -> Value {
    json!({"at": 1, "links": links, "buttons": {}, "merged": merged})
}

fn held_tops(meta: &Path) -> Tops {
    fs::read_to_string(meta.join("top/ws1.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .map(|top| ("ws1".to_owned(), std::sync::Arc::new(top)))
        .into_iter()
        .collect()
}

/// The agent and top views must agree with the sidebar.
fn progress_of(meta: &Path, agent_state: Option<&str>) -> Result<Value, String> {
    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"repos": {}}}}),
    )?;

    if let Some(state) = agent_state {
        put(meta, "agent/ws1.json", &json!({"state": state, "at": NOW}))?;
    }

    let probe = || Probe {
        now_ms: NOW,
        alive: &|_| false,
    };
    let view = |path: &str| {
        let settings = Settings {
            tops: held_tops(meta),
            ..Settings::of(&Value::Null, ob_provider_all::PROVIDERS.vocabulary())
        };

        view_with(meta, path, (probe(), BOTS), &settings, &|_| {
            Facts::default()
        })
        .map_err(|err| err.to_string())
    };
    let sidebar = view("sidebar")?;
    let agent = view("agent/ws1")?;
    let top = view("top/ws1")?;
    let from_sidebar = sidebar
        .pointer("/workspaces/0/state/progress")
        .cloned()
        .ok_or("no progress")?;

    assert_eq!(
        agent.pointer("/state/progress"),
        Some(&from_sidebar),
        "agent view"
    );
    assert_eq!(
        top.pointer("/state/progress"),
        Some(&from_sidebar),
        "top view"
    );
    Ok(from_sidebar)
}

fn word_cells(progress: &Value) -> Vec<&str> {
    progress["cells"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

struct Case {
    name: &'static str,
    cache: Option<Value>,
    phase: Option<Value>,
    local: Option<Value>,
    agent: Option<&'static str>,
    current: &'static str,
    text: &'static str,
    /// Cell index and the word it must read.
    cell: (usize, &'static str),
}

fn reviewer_cases() -> Vec<Case> {
    let reviewing = |name: &str| {
        let reviewers = json!([{"name": "Unheard", "state": "reviewing"},
            {"name": name, "state": "reviewing"}]);
        top_cache(
            &[link(1, "blocked", &json!({"reviewers": reviewers}))],
            &json!({}),
        )
    };
    vec![
        Case {
            name: "a stored Copilot review is waited in",
            cache: Some(reviewing("Copilot")),
            phase: None,
            local: None,
            agent: None,
            current: "ai-review",
            text: "AI review · Copilot",
            cell: (9, "running"),
        },
        Case {
            name: "a stored CodeRabbit review is advisory",
            cache: Some(reviewing("CodeRabbit")),
            phase: None,
            local: None,
            agent: None,
            current: "mergeable",
            text: "mergeable",
            cell: (9, "done"),
        },
    ]
}

fn cases() -> Vec<Case> {
    let failing_ci = top_cache(
        &[link(
            1,
            "failing",
            &json!({"head": "b", "ciFailedHead": "b", "hasChecks": true}),
        )],
        &json!({}),
    );
    let two = top_cache(
        &[
            link(1, "mergeable", &json!({"decision": "APPROVED"})),
            link(2, "pending", &json!({"checksPending": true})),
        ],
        &json!({}),
    );
    let unclaimed = top_cache(
        &[
            link(1, "mergeable", &json!({"decision": "APPROVED"})),
            link(
                2,
                "pending",
                &json!({"checksPending": true, "claimed": false}),
            ),
        ],
        &json!({}),
    );
    vec![
        Case {
            name: "no files is the work before a PR",
            cache: None,
            phase: None,
            local: None,
            agent: None,
            current: "plan",
            text: "plan",
            cell: (0, "pending"),
        },
        Case {
            name: "failing CI after a local review",
            cache: Some(failing_ci),
            phase: Some(json!({"phase": "mob-review", "at": 5})),
            local: Some(
                json!({"v": 2, "checks": {"r\tjust check": {"okAt": 9}}, "review": {"at": 8, "findings": 0}}),
            ),
            agent: None,
            current: "ci-fix",
            text: "CI fixes · failing",
            cell: (8, "failed"),
        },
        Case {
            name: "a merged cache is done",
            cache: Some(top_cache(
                &[link(1, "merged", &json!({}))],
                &json!({"r#1": "x"}),
            )),
            phase: None,
            local: None,
            agent: None,
            current: "merged",
            text: "merged",
            cell: (15, "done"),
        },
        Case {
            name: "the less advanced of two PRs",
            cache: Some(two),
            phase: None,
            local: None,
            agent: None,
            current: "ci",
            text: "CI · running",
            cell: (7, "running"),
        },
        Case {
            name: "a PR of a stack the workspace does not claim is left out",
            cache: Some(unclaimed),
            phase: None,
            local: None,
            agent: None,
            current: "merged",
            text: "mergeable",
            cell: (14, "done"),
        },
        Case {
            name: "the agent working turns the failed cell running",
            cache: None,
            phase: None,
            local: Some(json!({"v": 2, "checks": {"r\tjust check": {"okAt": 1, "failAt": 2}}})),
            agent: Some("busy"),
            current: "check-fix",
            text: "check fixes · check",
            cell: (3, "running"),
        },
    ]
}

#[test]
fn the_checks_step_lists_each_recorded_command_the_failing_ones_first() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    put(
        meta,
        "progress/ws1.json",
        &json!({"v": 2, "checks": {
            "app\tcargo clippy -p a": {"okAt": 1},
            "app\tcargo test -p a": {"failAt": 2},
            "app\tcargo clippy": {"failAt": 1},
            "web\tcargo test -p a": {"okAt": 1}
        }, "refused": {"app\tcargo test --workspace": 3}}),
    )?;

    let got = progress_of(meta, None)?;
    let checks = got["steps"]["list"]
        .as_array()
        .and_then(|steps| steps.iter().find(|step| step["key"] == "checks"))
        .map(|step| step["checks"].clone());

    assert_eq!(
        checks,
        Some(json!([
            {"command": "cargo test -p a", "passed": false},
            {"command": "cargo test --workspace", "passed": false, "refused": true},
            {"command": "cargo clippy -p a", "passed": true}
        ]))
    );
    Ok(())
}

#[test]
fn the_card_carries_the_bar_the_files_compute() -> Res {
    for case in cases().into_iter().chain(reviewer_cases()) {
        let dir = temp_dir()?;
        let meta = dir.path();

        for (rel, body) in [
            ("top/ws1.json", &case.cache),
            ("phase/ws1.json", &case.phase),
            ("progress/ws1.json", &case.local),
        ] {
            if let Some(body) = body {
                put(meta, rel, body)?;
            }
        }

        let got = progress_of(meta, case.agent)?;

        assert_eq!(
            (
                got["current"].as_str(),
                got["text"].as_str(),
                word_cells(&got).get(case.cell.0).copied()
            ),
            (Some(case.current), Some(case.text), Some(case.cell.1)),
            "{}",
            case.name
        );
    }
    Ok(())
}

#[test]
fn the_progress_is_the_json_shape_the_panes_read() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();

    put(
        meta,
        "top/ws1.json",
        &top_cache(&[link(1, "merged", &json!({}))], &json!({"r#1": "x"})),
    )?;

    let got = progress_of(meta, None)?;
    let typed: StateProgress =
        serde_json::from_value(got.clone()).map_err(|err| err.to_string())?;

    assert_eq!(
        word_cells(&got),
        [
            "done", "done", "done", "done", "done", "done", "done", "done", "clean", "done",
            "clean", "done", "clean", "done", "done", "done"
        ]
    );
    assert_eq!(typed.bar.len(), 19);
    assert_eq!(
        (
            got.pointer("/bar/0").cloned(),
            got.pointer("/bar/6").cloned(),
            got.get("mergeable").cloned(),
            got.get("closed").cloned()
        ),
        (
            Some(json!({"glyph": "■", "color": "purple"})),
            Some(json!({"glyph": "│", "color": "grey"})),
            Some(json!(false)),
            Some(json!(false))
        ),
    );
    Ok(())
}

#[test]
fn a_local_facts_file_of_another_version_drops_its_checks() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();

    put(
        meta,
        "progress/ws1.json",
        &json!({"v": 1, "checks": {"just check": {"okAt": 1}}, "review": {"at": 3, "findings": 2}}),
    )?;

    let got = progress_of(meta, None)?;

    assert_eq!(
        (
            word_cells(&got).get(2).copied(),
            word_cells(&got).get(4).copied(),
            word_cells(&got).get(5).copied()
        ),
        (Some("skipped"), Some("done"), Some("failed"))
    );
    Ok(())
}

/// The card's steps for a workspace on item 7 whose worklist row carries `label`.
fn steps_of_label(label: &str, local: &Value) -> Result<Value, String> {
    let dir = temp_dir()?;
    let meta = dir.path();

    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"repos": {"r": {"branch": "fix/7-x"}}}}}),
    )?;
    put(meta, "progress/ws1.json", local)?;

    let settings = Settings {
        worklist: Some(std::sync::Arc::new(json!({"rows": [
            {"repo": "r", "id": "7", "title": "t", "labels": [label]},
            {"repo": "other", "id": "7", "title": "t", "labels": ["spike"]}
        ]}))),
        ..Settings::of(&Value::Null, ob_provider_all::PROVIDERS.vocabulary())
    };
    let probe = Probe {
        now_ms: NOW,
        alive: &|_| false,
    };

    view_with(meta, "sidebar", (probe, BOTS), &settings, &|_| {
        Facts::default()
    })
    .map_err(|err| err.to_string())?
    .pointer("/workspaces/0/state/progress/steps")
    .cloned()
    .ok_or_else(|| "no steps".to_owned())
}

fn state_of<'a>(steps: &'a Value, key: &str) -> Option<&'a str> {
    steps["list"]
        .as_array()?
        .iter()
        .find(|step| step["key"] == key)?["state"]
        .as_str()
}

#[test]
fn the_card_lists_the_steps_the_kind_of_item_owes() -> Res {
    let none = json!({"v": 2});
    let before = json!({"v": 2, "steps": {"repos": {"r": {"receipts": {
        "entries": 1, "benchmark": {"before": true, "baselineAt": 5}
    }}}}});

    for (label, local, baseline) in [
        ("bug", &none, "not-needed"),
        ("performance", &none, "pending"),
        ("performance", &before, "done"),
    ] {
        let steps = steps_of_label(label, local)?;

        assert_eq!(state_of(&steps, "baseline"), Some(baseline), "{label}");
    }
    Ok(())
}
