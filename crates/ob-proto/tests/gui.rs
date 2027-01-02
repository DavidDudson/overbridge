//! The hand-edited GUI fixtures in `proto/fixtures/gui` must parse as the Rust view models and write back
//! unchanged.

use ob_proto::gui::{
    Agent, Apps, AppsUsage, Bindings, Changed, DiffNotes, DiffView, Feedback, FinishedTurnText,
    FinishedTurns, HeldReview, Hello, Inbox, LocalWork, PrThreads, Proposals, Prs, Requests,
    Resync, Review, Sidebar, Snapshot, SpawnSpec, Stats, TaskStatus, TicketDoc, Top, TopMenu,
    Turns, Worklist,
};
use ob_testkit::{fixture, read_json};
use pretty_assertions::assert_eq;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

const MIN_FIXTURES: usize = 18;

fn round_trip<T: Serialize + DeserializeOwned>(json: &Value, name: &str) -> Result<(), String> {
    let typed: T = serde_json::from_value(json.clone()).map_err(|err| format!("{name}: {err}"))?;
    let back = serde_json::to_value(&typed).map_err(|err| format!("{name}: {err}"))?;
    assert_eq!(&back, json, "{name}");
    Ok(())
}

#[test]
fn every_fixture_parses_as_its_model_and_writes_back_unchanged() -> Result<(), String> {
    let mut names: Vec<String> = std::fs::read_dir(fixture("gui"))
        .map_err(|err| err.to_string())?
        .flatten()
        .filter_map(|err| err.file_name().into_string().ok())
        .filter(|name| {
            std::path::Path::new(name)
                .extension()
                .is_some_and(|ext| ext == "json")
        })
        .collect();
    names.sort();
    assert!(names.len() >= MIN_FIXTURES, "gui fixtures: {}", names.len());

    for file in names {
        let json = read_json(&fixture("gui").join(&file))?;
        let schema = file.split('.').next().unwrap_or_default();
        let done = match schema {
            "gui-hello" => round_trip::<Hello>(&json, &file),
            "gui-changed" => round_trip::<Changed>(&json, &file),
            "gui-snapshot" => round_trip::<Snapshot>(&json, &file),
            "gui-resync" => round_trip::<Resync>(&json, &file),
            "gui-sidebar" => round_trip::<Sidebar>(&json, &file),
            "gui-agent" => round_trip::<Agent>(&json, &file),
            "gui-top" => round_trip::<Top>(&json, &file),
            "gui-worklist" => round_trip::<Worklist>(&json, &file),
            "gui-prs" => round_trip::<Prs>(&json, &file),
            "gui-stats" => round_trip::<Stats>(&json, &file),
            "gui-perf" => round_trip::<ob_proto::gui::perf::Perf>(&json, &file),
            "gui-procs" => round_trip::<ob_proto::gui::perf::Procs>(&json, &file),
            "gui-ws-checks" => round_trip::<ob_proto::gui::ws_checks::WsChecks>(&json, &file),
            "gui-check-queue" => round_trip::<ob_proto::gui::check_queue::CheckQueue>(&json, &file),
            "gui-checks" => round_trip::<ob_proto::gui::checks::Checks>(&json, &file),
            "gui-turns" => round_trip::<Turns>(&json, &file),
            "gui-finished-turns" => round_trip::<FinishedTurns>(&json, &file),
            "gui-finished-turn" => round_trip::<FinishedTurnText>(&json, &file),
            "gui-requests" => round_trip::<Requests>(&json, &file),
            "gui-proposals" => round_trip::<Proposals>(&json, &file),
            "gui-armadas" => round_trip::<ob_proto::gui::Armadas>(&json, &file),
            "gui-milestones" => round_trip::<ob_proto::gui::Milestones>(&json, &file),
            "gui-armada-summary" => round_trip::<ob_proto::gui::ArmadaSummary>(&json, &file),
            "gui-repos" => round_trip::<ob_proto::gui::Repos>(&json, &file),
            "gui-checkout" => round_trip::<ob_proto::gui::RepoCheckout>(&json, &file),
            "gui-artifacts" => round_trip::<ob_proto::gui::Artifacts>(&json, &file),
            "gui-review" => round_trip::<Review>(&json, &file),
            "gui-automation" => round_trip::<ob_proto::gui::Automation>(&json, &file),
            "gui-departures" => round_trip::<ob_proto::gui::Departures>(&json, &file),
            "gui-labels" => round_trip::<ob_proto::gui::Labels>(&json, &file),
            "gui-work-index" => round_trip::<ob_proto::gui::WorkIndex>(&json, &file),
            "gui-releases" => round_trip::<ob_proto::gui::Releases>(&json, &file),
            "gui-settings" => round_trip::<ob_proto::gui::ConfigSettings>(&json, &file),
            "gui-finished" => round_trip::<ob_proto::gui::Finished>(&json, &file),
            "gui-finished-summary" => round_trip::<ob_proto::gui::FinishedSummary>(&json, &file),
            "gui-held" => round_trip::<HeldReview>(&json, &file),
            "gui-pr-threads" => round_trip::<PrThreads>(&json, &file),
            "gui-ticket" => round_trip::<TicketDoc>(&json, &file),
            "gui-diff" => round_trip::<DiffView>(&json, &file),
            "gui-tasks" => round_trip::<TaskStatus>(&json, &file),
            "gui-inbox" => round_trip::<Inbox>(&json, &file),
            "gui-feedback" => round_trip::<Feedback>(&json, &file),
            "gui-apps" => round_trip::<Apps>(&json, &file),
            "gui-apps-usage" => round_trip::<AppsUsage>(&json, &file),
            "gui-spawn" => round_trip::<SpawnSpec>(&json, &file),
            "gui-diff-notes" => round_trip::<DiffNotes>(&json, &file),
            "gui-local" => round_trip::<LocalWork>(&json, &file),
            "gui-menu" => round_trip::<TopMenu>(&json, &file),
            "gui-bindings" => round_trip::<Bindings>(&json, &file),
            "gui-components" => round_trip::<ob_proto::gui::Components>(&json, &file),
            other => Err(format!("{file}: no model for {other}")),
        };
        done?;
    }
    Ok(())
}

#[test]
fn a_figure_prints_a_whole_value_as_an_integer_and_never_a_non_number() {
    for (value, text) in [
        (3.0, "3"),
        (-2.0, "-2"),
        (0.25, "0.25"),
        (1e16, "1e+16"),
        (f64::NAN, "0"),
        (f64::INFINITY, "0"),
    ] {
        let figure = ob_proto::gui::Figure::from(value);
        assert_eq!(serde_json::to_string(&figure).unwrap(), text);
    }
}

#[test]
fn a_field_a_newer_server_adds_is_ignored() {
    let json = serde_json::json!({ "key": "top:ws1", "added": true });
    let changed: Changed = serde_json::from_value(json).unwrap();
    assert_eq!(changed.key, "top:ws1");
}

#[test]
fn a_status_this_build_does_not_know_reads_as_unknown() {
    let json = serde_json::json!({
        "id": "i", "ws": "w", "argv": [], "cwd": "/", "why": "", "tainted": false, "taint": [],
        "createdAt": 1, "expiresAt": 2, "status": "snoozed", "digest": "d"
    });
    let row: ob_proto::gui::RequestRow = serde_json::from_value(json).unwrap();
    assert_eq!(serde_json::to_value(&row).unwrap()["status"], "unknown");
}
