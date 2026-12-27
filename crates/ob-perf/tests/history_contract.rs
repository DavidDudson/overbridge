//! Parses what `ob_history::perf` computes over its golden fixtures as [`Views`]. Most view fields
//! default when absent, so each section asserts fields a renamed producer would leave empty.

#![expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]

use std::fs;
use std::path::PathBuf;

use ob_history::deps::Deps;
use ob_history::perf;
use ob_perf::{Views, Window};
use pretty_assertions::assert_eq;

/// The `now` the golden fixtures are frozen at.
const NOW: f64 = 1_760_000_000_000.0;
/// 30 days after [`NOW`].
const LATER: f64 = 1_762_592_000_000.0;

fn golden_views(now: f64) -> Views {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ob-history/tests/golden/perf");
    let deps = fs::read_to_string(dir.join("deps.json")).expect("the golden deps");
    let deps: Deps = serde_json::from_str(&deps).expect("deps parse");
    let out = perf::compute(&dir.join("meta"), &deps, now).expect("the views compute");
    Views::parse(&out.to_string()).expect("the views parse")
}

/// Whether each section of a window holds a row with its key fields set.
#[expect(clippy::too_many_lines, reason = "one table row per section")]
fn populated(window: &Window) -> [(&'static str, bool); 15] {
    let dashboard = &window.dashboard;
    let pressure = &window.pressure;
    [
        (
            "workspaces",
            window
                .workspaces
                .iter()
                .any(|row| !row.ws.is_empty() && row.summary.turns > 0.0 && !row.stages.is_empty()),
        ),
        (
            "repos",
            window
                .repos
                .iter()
                .any(|row| !row.repo.is_empty() && row.count > 0.0 && !row.groups.is_empty()),
        ),
        (
            "dashboard",
            dashboard.sessions > 0.0 && dashboard.turns > 0.0 && dashboard.tool_calls > 0.0,
        ),
        (
            "commands",
            window
                .commands
                .iter()
                .any(|row| !row.label.is_empty() && row.count > 0 && row.ms > 0),
        ),
        (
            "prs",
            window
                .prs
                .iter()
                .any(|row| !row.repo.is_empty() && row.number > 0.0 && row.turns > 0.0),
        ),
        (
            "cycles",
            window.cycles.iter().any(|row| {
                // the fixtures hold no merged PR, so no row has a merge or total time
                !row.items.is_empty() && row.to_first_commit_ms.is_some() && row.to_pr_ms.is_some()
            }),
        ),
        (
            "pressure",
            pressure.runs > 0.0 && pressure.queued_ms > 0.0 && !pressure.hours.is_empty(),
        ),
        (
            "stages",
            window
                .stages
                .iter()
                .any(|row| !row.stage.is_empty() && row.entries > 0.0 && row.wall_ms > 0.0),
        ),
        (
            "reclaims",
            window
                .reclaims
                .iter()
                .any(|row| !row.ws.is_empty() && row.count > 0.0 && row.last_at > 0.0),
        ),
        (
            "denials",
            window
                .denials
                .iter()
                .any(|row| !row.rule.is_empty() && row.count > 0 && row.first_at > 0),
        ),
        (
            "usage",
            window
                .usage
                .iter()
                .any(|row| !row.ws.is_empty() && row.samples > 0 && row.covered_ms > 0),
        ),
        (
            "machine",
            window.machine.as_ref().is_some_and(|machine| {
                machine.from.is_some() && machine.cpu.iter().any(Option::is_some)
            }),
        ),
        (
            "limits",
            window
                .limits
                .as_ref()
                .is_some_and(|limits| limits.five_hour.is_some() && limits.weekly.is_some()),
        ),
        (
            "errors",
            window
                .errors
                .iter()
                .any(|row| !row.message.is_empty() && row.count > 0),
        ),
        (
            "calls",
            window
                .calls
                .iter()
                .any(|row| !row.id.is_empty() && !row.tool.is_empty() && row.at > 0),
        ),
    ]
}

#[test]
fn every_section_of_the_computed_views_is_populated() {
    let views = golden_views(NOW);
    let window = views.windows.get("all").expect("the all-time window");

    let empty: Vec<&str> = populated(window)
        .into_iter()
        .filter_map(|(section, full)| (!full).then_some(section))
        .collect();

    assert_eq!(empty, Vec::<&str>::new());
    assert!(views.at.is_some_and(|at| at > 0.0), "at");
}

#[test]
fn the_computed_idle_workspaces_are_populated() {
    // no fixture claim is idle at `NOW`
    let views = golden_views(LATER);

    assert!(views.idle_days.is_some_and(|days| days > 0.0), "idleDays");
    assert!(
        views
            .idle
            .iter()
            .any(|row| !row.ws.is_empty() && row.idle_days > 0.0 && row.last_turn_at.is_some()),
        "idle"
    );
}
