//! Every `proto/fixtures/gui-input` file must build `proto/fixtures/gui/<same name>.json`.

use ob_perf::gui as perf_views;
use ob_proto::gui::perf::{Perf, Procs};
use ob_proto::gui::{
    Agent, Apps, AppsUsage, Armadas, Artifacts, Components, HeldReview, Inbox, Proposals, Prs,
    RepoCheckout, Requests, Review, Sidebar, TaskStatus, Top, Turns, Worklist,
};
use ob_testkit::{fixture, read_json};
use ob_view::apps::{self, apps};
use ob_view::apps_usage::{self, apps_usage};
use ob_view::armadas::{self, armadas};
use ob_view::artifacts::{self, artifacts};
use ob_view::checkout;
use ob_view::components::components;
use ob_view::finished;
use ob_view::finished_turns;
use ob_view::held::{self, held};
use ob_view::inbox::{self, inbox};
use ob_view::proposals::{self, proposals};
use ob_view::prs::{self, prs};
use ob_view::requests::{self, requests};
use ob_view::review::{self, review};
use ob_view::sidebar::{self, AgentInput, agent, sidebar};
use ob_view::tasks::{self, tasks};
use ob_view::top::{self, top};
use ob_view::turns::{self, turns};
use ob_view::worklist::{self, worklist};
use pretty_assertions::assert_eq;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

const MIN_INPUTS: usize = 15;

#[derive(serde::Deserialize)]
struct TurnLog {
    #[serde(flatten)]
    input: finished_turns::Input,
    said: Vec<finished_turns::Said>,
    #[serde(default)]
    turn: u64,
}

fn build<In: DeserializeOwned, Out: Serialize>(
    input: &Value,
    name: &str,
    make: impl FnOnce(In) -> Out,
) -> Result<Value, String> {
    let typed: In =
        serde_json::from_value(input.clone()).map_err(|err| format!("{name}: {err}"))?;
    serde_json::to_value(make(typed)).map_err(|err| format!("{name}: {err}"))
}

fn built(input: &Value, file: &str) -> Result<Value, String> {
    match file.split('.').next().unwrap_or_default() {
        "gui-sidebar" => build(input, file, |index: sidebar::Input| -> Sidebar {
            sidebar(&index)
        }),
        "gui-agent" => build(input, file, |index: AgentInput| -> Agent { agent(index) }),
        "gui-top" => build(input, file, |index: top::Input| -> Top { top(index) }),
        "gui-worklist" => build(input, file, |index: worklist::Input| -> Worklist {
            worklist(index)
        }),
        "gui-prs" => build(input, file, |index: prs::Input| -> Prs { prs(index) }),
        "gui-turns" => build(input, file, |index: turns::Input| -> Turns { turns(index) }),
        "gui-finished-turns" => build(input, file, |index: TurnLog| {
            finished_turns::turns(&index.input, &index.said)
        }),
        "gui-finished-turn" => build(input, file, |index: TurnLog| {
            finished_turns::turn(&index.input, &index.said, index.turn)
        }),
        "gui-requests" => build(input, file, |index: requests::Input| -> Requests {
            requests(index)
        }),
        "gui-armadas" => build(input, file, |index: armadas::Input| -> Armadas {
            armadas(index)
        }),
        "gui-armada-summary" => build(input, file, |index: ob_view::armada_summary::Input| {
            ob_view::armada_summary::summary(&index)
        }),
        "gui-repos" => build(input, file, |index: ob_view::repos::Input| {
            ob_view::repos::repos(index)
        }),
        "gui-artifacts" => build(input, file, |index: artifacts::Input| -> Artifacts {
            artifacts(index)
        }),
        "gui-proposals" => build(input, file, |index: proposals::Input| -> Proposals {
            proposals(index)
        }),
        "gui-components" => build(input, file, |index: Components| -> Components {
            components(index.server, index.mcp, index.holders)
        }),
        "gui-checkout" => build(input, file, |index: checkout::Input| -> RepoCheckout {
            checkout::checkout(index)
        }),
        "gui-apps" => build(input, file, |index: apps::Input| -> Apps { apps(index) }),
        "gui-apps-usage" => build(input, file, |index: apps_usage::Input| -> AppsUsage {
            apps_usage(index)
        }),
        "gui-tasks" => build(input, file, |index: tasks::Input| -> TaskStatus {
            tasks(&index)
        }),
        "gui-automation" => build(input, file, |index: ob_view::automation::Input| {
            ob_view::automation::automation(index)
        }),
        "gui-labels" => build(input, file, |index: ob_view::labels::Input| {
            ob_view::labels::labels(index)
        }),
        "gui-departures" => build(input, file, |index: ob_view::departures::Input| {
            ob_view::departures::departures(&index)
        }),
        "gui-work-index" => build(input, file, |index: ob_view::work_index::Input| {
            ob_view::work_index::work_index(&index)
        }),
        "gui-releases" => build(input, file, |index: ob_view::releases::Input| {
            ob_view::releases::releases(index)
        }),
        "gui-settings" => build(input, file, |index: ob_view::settings_view::Input| {
            ob_view::settings_view::settings(index)
        }),
        "gui-finished" => build(input, file, |index: finished::ListInput| {
            finished::list(&index)
        }),
        "gui-finished-summary" => build(input, file, |index: finished::Input| {
            finished::summary(&index)
        }),
        "gui-milestones" => build(input, file, ob_view::milestones::milestones),
        "gui-inbox" => build(input, file, |index: inbox::Input| -> Inbox {
            inbox(&index)
        }),
        "gui-feedback" => build(input, file, |index: ob_view::feedback::Input| {
            ob_view::feedback::feedback(index)
        }),
        "gui-held" => build(input, file, |index: held::Input| -> HeldReview {
            held(index)
        }),
        "gui-review" => build(input, file, |index: review::Input| -> Review {
            review(index)
        }),
        "gui-perf" => build(input, file, |index: perf_views::Input| -> Perf {
            perf_views::perf(index)
        }),
        "gui-procs" => build(input, file, |index: perf_views::ProcsInput| -> Procs {
            perf_views::procs(index)
        }),
        other => Err(format!("{file}: no builder for {other}")),
    }
}

#[test]
fn every_input_builds_the_model_the_typescript_builder_made() -> Result<(), String> {
    let mut names: Vec<String> = std::fs::read_dir(fixture("gui-input"))
        .map_err(|err| err.to_string())?
        .flatten()
        .filter_map(|err| err.file_name().into_string().ok())
        .filter(|count| {
            std::path::Path::new(count)
                .extension()
                .is_some_and(|elem| elem == "json")
        })
        .collect();
    names.sort();
    assert!(names.len() >= MIN_INPUTS, "gui inputs: {}", names.len());

    for file in names {
        let input = read_json(&fixture("gui-input").join(&file))?;
        let mut want = read_json(&fixture("gui").join(&file))?;
        // obd adds its own stats after the builder
        if let Some(map) = want.as_object_mut() {
            map.remove("overbridge");
        }
        let got = built(&input, &file)?;
        assert_eq!(got, want, "{file}");
    }
    Ok(())
}

#[test]
fn a_workspace_lists_in_file_order_not_sorted_order() -> Result<(), String> {
    let input = serde_json::json!({
        "state": { "version": 1, "workspaces": {
            "zeta": { "repos": { "lib": { "pr": 2 }, "app": { "branch": "b" } } },
            "alpha": { "repos": {} }
        } }
    });
    let got = build(&input, "order", |index: sidebar::Input| sidebar(&index))?;
    let order: Vec<&str> = got["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|work| work["ws"].as_str())
        .collect();
    assert_eq!(order, ["zeta", "alpha"]);
    let repos: Vec<&str> = got["workspaces"][0]["repos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["repo"].as_str())
        .collect();
    assert_eq!(repos, ["lib", "app"]);
    Ok(())
}

#[test]
fn what_the_hook_adds_to_an_agent_file_never_reaches_the_gui() -> Result<(), String> {
    let input = serde_json::json!({
        "ws": "w",
        "agent": { "state": "busy", "at": 9, "since": 5, "bg": [1], "agents": 2, "newer": true }
    });
    let got = build(&input, "agent", agent_of)?;
    assert_eq!(
        got,
        serde_json::json!({ "ws": "w", "agent": { "state": "busy", "since": 5 } })
    );
    Ok(())
}

fn agent_of(input: AgentInput) -> Agent {
    agent(input)
}

#[test]
fn a_state_a_newer_hook_writes_shows_as_unknown_in_the_sidebar() -> Result<(), String> {
    let input = serde_json::json!({
        "state": { "version": 1, "workspaces": { "w": { "repos": {}, "iceboxed": { "since": "t", "blocked": { "on": { "ws": "x" } } } } } },
        "agents": { "w": { "state": "snoozing" } }
    });
    let got = build(&input, "state", |index: sidebar::Input| sidebar(&index))?;
    assert_eq!(
        got,
        serde_json::json!({ "workspaces": [
            { "ws": "w", "agent": { "state": "unknown" }, "repos": [], "iceboxed": true, "blocked": true, "group": "paused", "hold": { "reason": "blocked", "standing": "paused", "workspace": "x" } }
        ] })
    );
    Ok(())
}

#[test]
fn a_turn_with_no_files_lists_none_and_the_trees_stay_out() -> Result<(), String> {
    let input = serde_json::json!({
        "ws": "w",
        "ring": [{ "at": 3, "start": { "app": "abc" }, "end": { "app": "def" }, "prompt": "go" }]
    });
    let got = build(&input, "turns", |index: turns::Input| turns(index))?;
    assert_eq!(
        got,
        serde_json::json!({ "ws": "w", "turns": [{ "at": 3, "prompt": "go", "files": [], "running": false, "category": "other", "tools": [] }], "categories": [{ "category": "other", "turns": 1, "ms": 0, "tokens": 0, "output": 0 }] })
    );
    Ok(())
}

#[test]
fn the_tool_tables_hold_no_command_that_lists_or_decides_requests() -> Result<(), String> {
    const USER_ONLY: [&str; 6] = ["ls", "show", "approve", "deny", "grants", "revoke"];
    for table in ["native-tools.json", "mcp-tools.json"] {
        let json = read_json(&ob_testkit::repo_root().join("proto").join(table))?;
        let tools = json["tools"]
            .as_array()
            .ok_or_else(|| format!("{table}: no tools"))?;
        for tool in tools {
            let cli: Vec<&str> = tool["cli"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|word| word.as_str())
                .collect();
            let asks_for_requests = cli.first() == Some(&"request")
                && cli.get(1).is_some_and(|sub| USER_ONLY.contains(sub));
            assert!(!asks_for_requests, "{table}: {cli:?} reads requests");
        }
    }
    Ok(())
}
