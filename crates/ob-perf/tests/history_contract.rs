//! Parses what `ob_history::perf` computes over its golden fixtures as [`Views`]. Most view fields
//! default when absent, so each section asserts fields a renamed producer would leave empty.

#![expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use ob_history::deps::Deps;
use ob_history::perf;
use ob_perf::{Views, Window};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

/// The `now` the golden fixtures are frozen at.
const NOW: f64 = 1_760_000_000_000.0;
/// 30 days after [`NOW`].
const LATER: f64 = 1_762_592_000_000.0;

fn golden_output(now: f64) -> Value {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ob-history/tests/golden/perf");
    let deps = fs::read_to_string(dir.join("deps.json")).expect("the golden deps");
    let deps: Deps = serde_json::from_str(&deps).expect("deps parse");
    perf::compute(&dir.join("meta"), &deps, now).expect("the views compute")
}

fn golden_views(now: f64) -> Views {
    Views::parse(&golden_output(now).to_string()).expect("the views parse")
}

/// What the producer emits and no view type declares. Add a path only for a value the pane does
/// not draw.
const UNREAD: [&str; 85] = [
    "cycles[].createdAt",
    "cycles[].firstCommitAt",
    "cycles[].prOpenedAt",
    "dashboard.checks.*.failed",
    "dashboard.checks.*.queuedMs",
    "dashboard.commands.*.cls",
    "dashboard.commands.*.count",
    "dashboard.commands.*.ctx",
    "dashboard.commands.*.ctxN",
    "dashboard.commands.*.failed",
    "dashboard.commands.*.maxMs",
    "dashboard.commands.*.ms",
    "dashboard.groups.*.cls",
    "dashboard.groups.*.fulls[]",
    "dashboard.groups.*.maxMs",
    "dashboard.interrupted",
    "dashboard.skillTokens.*.output",
    "dashboard.subagents.tokens.cacheCreate1h",
    "dashboard.subagents.tokens.webFetch",
    "dashboard.subagents.tokens.webSearch",
    "dashboard.subagents.types.*.count",
    "dashboard.subagents.types.*.ms",
    "dashboard.subagents.types.*.priced",
    "dashboard.subagents.types.*.tokens",
    "dashboard.subagents.types.*.usd",
    "dashboard.tokens.cacheCreate1h",
    "dashboard.tokens.models.*",
    "dashboard.tokens.webFetch",
    "dashboard.tokens.webSearch",
    "dashboard.toolFailures",
    "dashboard.userMs",
    "errors[].fp",
    "errors[].op.ms",
    "limits.fiveHour.coveredMs",
    "limits.fiveHour.hitsLimit",
    "limits.fiveHour.last.at",
    "limits.fiveHour.samples",
    "limits.fiveHour.windows",
    "limits.fiveHourSeries[]",
    "limits.from",
    "limits.to",
    "limits.weekly.coveredMs",
    "limits.weekly.hitsLimit",
    "limits.weekly.last.at",
    "limits.weekly.samples",
    "limits.weekly.windows",
    "limits.weeklySeries[]",
    "limits.workingHours.breaks[].endMin",
    "limits.workingHours.breaks[].startMin",
    "limits.workingHours.days[]",
    "limits.workingHours.endMin",
    "limits.workingHours.startMin",
    "machine.stats.last.kind",
    "machine.stats.last.memAvailKb",
    "machine.stats.last.psiCpu",
    "machine.stats.last.psiIo",
    "machine.stats.last.swapUsedPercent",
    "pressure.hours[].maxQueuedMs",
    "pressure.hours[].unattributedMs",
    "pressure.hours[].untrackedMs",
    "prs[].approvedAt",
    "prs[].commits",
    "prs[].createdAt",
    "prs[].firstGreenAt",
    "prs[].firstReviewAt",
    "prs[].item",
    "prs[].mergedAt",
    "prs[].readyAt",
    "prs[].url",
    "repos[].groups.*.cls",
    "repos[].groups.*.maxMs",
    "reviews[]",
    "stages[].awayMs",
    "stages[].checkQueueMs",
    "stages[].checkRunMs",
    "stages[].idleMs",
    "stages[].modelMs",
    "stages[].permissionMs",
    "stages[].pricedSubagents",
    "stages[].pricedTurns",
    "stages[].questionMs",
    "stages[].subagents",
    "stages[].toolCalls",
    "stages[].toolMs",
    "stages[].unpricedTurns",
];

/// The producer's map keys are fixture data, and a workspace's summary has the dashboard's shape.
fn shape(path: &str) -> String {
    let path = path
        .trim_start_matches(".windows.all.")
        .replace("workspaces[].summary.", "dashboard.")
        .replace("workspaces[].stages[]", "stages[]");
    if path.starts_with("reviews[]") {
        return "reviews[]".to_owned();
    }
    let mut after_map = false;
    let segments: Vec<&str> = path
        .split('.')
        .map(|segment| {
            let shown = if after_map { "*" } else { segment };
            after_map = [
                "groups",
                "commands",
                "skillTokens",
                "types",
                "models",
                "checks",
            ]
            .contains(&segment);
            shown
        })
        .collect();
    segments.join(".")
}

/// Calls `edit` on every scalar under `value` with its path, array items sharing one path.
fn visit(value: &mut Value, path: &str, edit: &mut dyn FnMut(&str, &mut Value)) {
    match value {
        Value::Object(map) => map
            .iter_mut()
            .for_each(|(key, item)| visit(item, &format!("{path}.{key}"), edit)),
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| visit(item, &format!("{path}[]"), edit)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => edit(path, value),
    }
}

/// Another value of the same type.
fn bump(value: &mut Value) {
    match value {
        Value::Bool(flag) => *flag = !*flag,
        Value::Number(number) => {
            *value = number.as_i64().map_or_else(
                || json!(number.as_f64().map(|float| float + 1.0)),
                |whole| json!(whole.saturating_add(1)),
            );
        }
        Value::String(text) => text.push('~'),
        Value::Null | Value::Array(_) | Value::Object(_) => {}
    }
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

/// A renamed producer key is one the reader no longer notices, so it shows up in this list.
#[test]
fn the_reader_notices_every_value_the_producer_emits() {
    let mut out = golden_output(LATER);
    let all = out["windows"]["all"].take();
    out["windows"] = json!({ "all": all });
    let read = |views: &Value| Views::parse(&views.to_string()).map(|views| format!("{views:?}"));
    let want = read(&out).expect("the views parse");
    let mut paths = BTreeSet::new();
    visit(&mut out.clone(), "", &mut |path, value| {
        if !value.is_null() {
            paths.insert(shape(path));
        }
    });

    let ignored: Vec<String> = paths
        .into_iter()
        .filter(|target| {
            let mut changed = out.clone();
            visit(&mut changed, "", &mut |path, value| {
                if shape(path) == *target {
                    bump(value);
                }
            });
            read(&changed).is_ok_and(|got| got == want)
        })
        .collect();

    assert_eq!(ignored, UNREAD);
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
