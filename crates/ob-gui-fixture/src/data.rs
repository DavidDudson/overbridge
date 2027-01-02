use serde_json::{Value, json};

use crate::chat;
use crate::code::{DIFF_PATCH, MATTERS_PATCH, SIGNATURES_PATCH, SIGNATURES_SOURCE, patched_source};
use crate::reply::{Reply, Table};
use crate::scenario::Scenario;

const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
const TOP: &str = include_str!("../../../proto/fixtures/gui/gui-top.full.json");
const HELD: &str = include_str!("../../../proto/fixtures/gui/gui-held.full.json");
pub(crate) const REVIEW_WS: &str = "app-review-7";
const HEADERS: [(&str, &str); 5] = [
    (
        "bare",
        include_str!("../../../proto/fixtures/gui/gui-top.bare.json"),
    ),
    (
        "draft",
        include_str!("../../../proto/fixtures/gui/gui-top.draft.json"),
    ),
    (
        "failing",
        include_str!("../../../proto/fixtures/gui/gui-top.failing.json"),
    ),
    (
        "stacked",
        include_str!("../../../proto/fixtures/gui/gui-top.stacked.json"),
    ),
    (
        "repos",
        include_str!("../../../proto/fixtures/gui/gui-top.repos.json"),
    ),
];
const TURNS: &str = include_str!("../../../proto/fixtures/gui/gui-turns.full.json");
const WORKLIST: &str = include_str!("../../../proto/fixtures/gui/gui-worklist.full.json");
const PRS: &str = include_str!("../../../proto/fixtures/gui/gui-prs.full.json");
const STATS: &str = include_str!("../../../proto/fixtures/gui/gui-stats.full.json");
const PERF: &str = include_str!("../../../proto/fixtures/gui/gui-perf.full.json");
const WS_CHECKS: &str = include_str!("../../../proto/fixtures/gui/gui-ws-checks.full.json");
const CHECK_QUEUE: &str = include_str!("../../../proto/fixtures/gui/gui-check-queue.full.json");
const PERF_WINDOWS: [&str; 4] = ["1h", "24h", "7d", "all"];
const LABELS: &str = include_str!("../../../proto/fixtures/gui/gui-labels.full.json");
const REQUESTS: &str = include_str!("../../../proto/fixtures/gui/gui-requests.full.json");
const REQUEST_KINDS: &str = include_str!("../../../proto/fixtures/gui/gui-requests.kinds.json");
const PROPOSALS: &str = include_str!("../../../proto/fixtures/gui/gui-proposals.full.json");
const REVIEW: &str = include_str!("../../../proto/fixtures/gui/gui-review.full.json");
const MENU: &str = include_str!("../../../proto/fixtures/gui/gui-menu.full.json");
const BINDINGS: &str = include_str!("../../../proto/fixtures/gui/gui-bindings.full.json");
const LOCAL: &str = include_str!("../../../proto/fixtures/gui/gui-local.full.json");
const LOCAL_EMPTY: &str = include_str!("../../../proto/fixtures/gui/gui-local.empty.json");
const APPS: &str = include_str!("../../../proto/fixtures/gui/gui-apps.full.json");
const APPS_EMPTY: &str = include_str!("../../../proto/fixtures/gui/gui-apps.empty.json");
const COMPONENTS: &str = include_str!("../../../proto/fixtures/gui/gui-components.full.json");
const CHECKS_QUEUE: &str = include_str!("../../../proto/fixtures/gui/gui-checks.queue.json");
const CHECKS_RUNS: &str = include_str!("../../../proto/fixtures/gui/gui-checks.runs.json");
const CHECKS_TARGETS: &str = include_str!("../../../proto/fixtures/gui/gui-checks.targets.json");
const CHECKS_COMMANDS: &str = include_str!("../../../proto/fixtures/gui/gui-checks.commands.json");
const CHECKS_CALLS: &str = include_str!("../../../proto/fixtures/gui/gui-checks.calls.json");
const TASKS: &str = include_str!("../../../proto/fixtures/gui/gui-tasks.full.json");
const INBOX: &str = include_str!("../../../proto/fixtures/gui/gui-inbox.full.json");
const FEEDBACK: &str = include_str!("../../../proto/fixtures/gui/gui-feedback.full.json");
const APPS_USAGE: &str = include_str!("../../../proto/fixtures/gui/gui-apps-usage.full.json");
const FINISHED: &str = include_str!("../../../proto/fixtures/gui/gui-finished.full.json");
const AUTOMATION: &str = include_str!("../../../proto/fixtures/gui/gui-automation.full.json");
const RELEASES: &str = include_str!("../../../proto/fixtures/gui/gui-releases.full.json");
const WORK_INDEX: &str = include_str!("../../../proto/fixtures/gui/gui-work-index.full.json");
const WORK_INDEX_EMPTY: &str =
    include_str!("../../../proto/fixtures/gui/gui-work-index.empty.json");
const FINISHED_SUMMARY: &str =
    include_str!("../../../proto/fixtures/gui/gui-finished-summary.full.json");
const FINISHED_TURNS: &str =
    include_str!("../../../proto/fixtures/gui/gui-finished-turns.full.json");
const FINISHED_TURN: &str = include_str!("../../../proto/fixtures/gui/gui-finished-turn.full.json");
const SETTINGS: &str = r#"{"mods":[{"name":"compact-work","bundled":true},{"name":"focus-rows","pending":["web-142"]}],"file":"/srv/ob/config.yml","repos":[{"name":"api","settings":[{"key":"check-queue.stall-seconds","value":"30","source":"app","perRepo":true,"restart":false},{"key":"agent-roles.implementer.effort","value":"\"max\"","source":"app","perRepo":true,"restart":false}]}],"settings":[{"key":"mods-off","value":"[]","source":"default","perRepo":false,"restart":false},{"key":"defaults.comments.mode","value":"\"all\"","source":"default","perRepo":true,"restart":false},{"key":"defaults.agent.local-review","value":"null","source":"default","perRepo":true,"restart":false},{"key":"defaults.agent.approvals.comments","value":"true","source":"default","perRepo":true,"restart":false},{"key":"defaults.agent.approvals.agent-files","value":"false","source":"default","perRepo":true,"restart":false},{"key":"defaults.agent.approvals.readmes","value":"false","source":"default","perRepo":true,"restart":false},{"key":"defaults.agent.approvals.docs","value":"false","source":"default","perRepo":true,"restart":false},{"key":"defaults.loop.approve","value":"\"ask\"","source":"default","perRepo":true,"restart":false},{"key":"defaults.agent.pr-open","value":"\"draft\"","source":"default","perRepo":true,"restart":false},{"key":"defaults.agent.auto-merge","value":"false","source":"default","perRepo":true,"restart":false},{"key":"watch.automerge","value":"true","source":"default","perRepo":false,"restart":false},{"key":"defaults.check-queue.max-parallel","value":"8","source":"config","line":14,"perRepo":true,"restart":false},{"key":"defaults.check-queue.heavy-max-parallel","value":"2","source":"default","perRepo":true,"restart":false},{"key":"defaults.check-queue.max-load-percent","value":"150","source":"app","perRepo":true,"restart":false},{"key":"defaults.check-queue.stall-seconds","value":"90","source":"default","perRepo":true,"restart":false},{"key":"defaults.check-queue.timeout-seconds","value":"1800","source":"default","perRepo":true,"restart":false},{"key":"defaults.check-queue.wait-seconds","value":"600","source":"default","perRepo":true,"restart":false},{"key":"state.rows","value":"[]","source":"default","perRepo":false,"restart":false},{"key":"defaults.hooks.post-add","value":"\"direnv allow\"","source":"config","line":22,"perRepo":true,"restart":false},{"key":"defaults.hooks.pre-remove","value":"[\"just check-pushed\"]","source":"config","line":23,"perRepo":true,"restart":false},{"key":"defaults.hooks.enabled.post-add","value":"true","source":"default","perRepo":true,"restart":false},{"key":"defaults.hooks.enabled.post-checkout","value":"true","source":"default","perRepo":true,"restart":false},{"key":"defaults.hooks.enabled.post-pr","value":"true","source":"default","perRepo":true,"restart":false},{"key":"defaults.hooks.enabled.pre-remove","value":"true","source":"default","perRepo":true,"restart":false},{"key":"defaults.hooks.enabled.sync-conflict","value":"true","source":"default","perRepo":true,"restart":false},{"key":"defaults.icebox.idle-days","value":"null","source":"default","perRepo":true,"restart":false},{"key":"life.sweep-interval","value":"\"1m\"","source":"default","perRepo":false,"restart":false},{"key":"life.branches.interval","value":"\"6h\"","source":"default","perRepo":false,"restart":false},{"key":"life.branches.remote.repos","value":"[]","source":"default","perRepo":false,"restart":false},{"key":"stack.max-depth","value":"4","source":"app","perRepo":false,"restart":false},{"key":"guard.browser-mcp","value":"false","source":"default","perRepo":false,"restart":false},{"key":"guard.deny","value":"[{\"pattern\":\"terraform apply\",\"reason\":\"Ask me first.\"}]","source":"app","perRepo":false,"restart":false},{"key":"checkq.cache.failure-max-age","value":"\"10m\"","source":"default","perRepo":false,"restart":false},{"key":"checkq.cache.test-failure-max-age","value":"\"2m\"","source":"default","perRepo":false,"restart":false},{"key":"sandbox.mode","value":"\"observe\"","source":"default","perRepo":false,"restart":false},{"key":"lsp.enabled","value":"false","source":"default","perRepo":false,"restart":false},{"key":"defaults.ide","value":"\"zed\"","source":"app","perRepo":true,"restart":false},{"key":"defaults.shell","value":"null","source":"default","perRepo":true,"restart":false},{"key":"github-orgs","value":"[\"acme\"]","source":"app","perRepo":false,"restart":false},{"key":"skill-extensions","value":"[]","source":"default","perRepo":false,"restart":false},{"key":"gui-views.list-width","value":"360","source":"default","perRepo":false,"restart":false},{"key":"gui-chat.enabled","value":"false","source":"default","perRepo":false,"restart":false},{"key":"defaults.button-layout","value":"[]","source":"default","perRepo":true,"restart":false},{"key":"agent-roles.orchestrator.model","value":"null","source":"default","perRepo":false,"restart":false},{"key":"agent-roles.orchestrator.effort","value":"null","source":"default","perRepo":false,"restart":false},{"key":"agent-roles.implementer.model","value":"\"opus\"","source":"app","perRepo":true,"restart":false},{"key":"agent-roles.implementer.effort","value":"\"high\"","source":"config","line":9,"perRepo":true,"restart":false},{"key":"agent-roles.reviewer.model","value":"\"opus\"","source":"app","perRepo":true,"restart":false},{"key":"agent-roles.reviewer.effort","value":"null","source":"default","perRepo":true,"restart":false},{"key":"agent-roles.check-wake.model","value":"null","source":"default","perRepo":true,"restart":false},{"key":"agent-roles.check-wake.effort","value":"\"low\"","source":"app","perRepo":true,"restart":false},{"key":"agent-roles.planning.model","value":"null","source":"default","perRepo":true,"restart":false},{"key":"agent-roles.planning.effort","value":"null","source":"default","perRepo":true,"restart":false}],"registered":[{"name":"app","github":"found","slug":"acme/app","shell":"nix develop","ownShell":true,"workspaces":["ws1"]},{"name":"lib","github":"found","slug":"acme/lib","shell":"","ownShell":false,"workspaces":[]},{"name":"old-app","github":"moved","slug":"acme/old-app","movedTo":"acme/app","shell":"","ownShell":false,"workspaces":[]}],"buttons":[{"buttons":[{"id":"docs","label":"Docs","kind":"url","status":true},{"id":"preview","label":"Preview","kind":"run","status":true,"left":true},{"id":"logs","label":"Logs","kind":"run","status":true},{"id":"tail","label":"Tail","kind":"run","status":false}]}]}"#;
const PROCS: &str = r#"{"at":1,"groups":[{"name":"ws1","kind":"workspace","urgent":false,"procs":3,"cpuPct":15,"rssKb":3250586,"roots":[{"pid":4100,"comm":"claude","label":"claude","cpuPct":6,"rssKb":620000,"elapsedSeconds":11040,"children":[{"pid":4188,"comm":"cargo","label":"cargo test -p audit","cpuPct":8.4,"rssKb":2630586,"elapsedSeconds":64,"children":[]}]}],"series":[{"cpuPct":6,"rssKb":2100000},{"cpuPct":42,"rssKb":2500000},{"cpuPct":30,"rssKb":3100000},{"cpuPct":61,"rssKb":3400000},{"cpuPct":15,"rssKb":3250586}],"subagents":[{"id":"a1","kind":"explore"},{"id":"a2","kind":"review"}]}]}"#;
pub(crate) const ACTION_PATH: &str = "/v1/action";
pub(crate) const ARMADAS_PATH: &str = "/view/armadas";
const ARMADA_SUMMARY: &str =
    include_str!("../../../proto/fixtures/gui/gui-armada-summary.full.json");
pub(crate) const LOG_PATH: &str = "/ci/logs";
const FAILED_LOG: &str = "check 'lint' [fetched]\nlint: clippy\n  error: unused variable: `slug`\n    --> src/ci/logs.rs:106:5\n  error: could not compile `app` due to 1 previous error\n";
/// A backup whose push was refused.
const ACTION_FAILED: &str = r#"{"id":"fixture","status":"failed","output":"","error":"overbridge: backing up ws1/app failed: remote rejected; nothing was removed"}"#;
const SIDEBAR_EMPTY: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.empty.json");
const WORKLIST_EMPTY: &str = include_str!("../../../proto/fixtures/gui/gui-worklist.empty.json");
const PRS_EMPTY: &str = include_str!("../../../proto/fixtures/gui/gui-prs.empty.json");
const REQUESTS_EMPTY: &str = include_str!("../../../proto/fixtures/gui/gui-requests.empty.json");
const PROPOSALS_EMPTY: &str = include_str!("../../../proto/fixtures/gui/gui-proposals.empty.json");
const REVIEW_EMPTY: &str = include_str!("../../../proto/fixtures/gui/gui-review.empty.json");
const REPOS: &str = include_str!("../../../proto/fixtures/gui/gui-repos.full.json");
const CHECKOUT: &str = include_str!("../../../proto/fixtures/gui/gui-checkout.full.json");
const ARTIFACTS: &str = include_str!("../../../proto/fixtures/gui/gui-artifacts.full.json");
const ARMADAS_EMPTY: &str = include_str!("../../../proto/fixtures/gui/gui-armadas.empty.json");
const ARMADA_RUNNING: &str = include_str!("../../../proto/fixtures/gui/gui-armadas.full.json");
const ARMADA_BLOCKED: &str = include_str!("../../../proto/fixtures/gui/gui-armadas.blocked.json");
const ARMADA_FINISHED: &str = include_str!("../../../proto/fixtures/gui/gui-armadas.finished.json");

/// Breakable only at spaces.
const LONG_TEXT: &str = "Reconcile the notification preferences migration with the legacy account settings export, \
    backfill the audit trail for every tenant that opted out before the schema change, and keep the rollout behind a flag \
    until the dashboards stop disagreeing";
const UNICODE_TEXT: &str = "修复登录页面 🚀 バグ修正 — исправить ошибку · إصلاح الخطأ ✔ café ñandú";
/// Keys holding free text from an agent or a person.
const TEXT_KEYS: [&str; 6] = ["goal", "title", "headline", "why", "prompt", "message"];
const MANY: u32 = 80;

/// One scenario before it is split into the served paths.
struct Views {
    sidebar: Value,
    armadas: Value,
    top: Value,
    turns: Value,
    worklist: Value,
    prs: Value,
    stats: Value,
    requests: Value,
    proposals: Value,
    review: Value,
    local: Value,
    apps: Value,
    apps_usage: Value,
    procs: Value,
    milestones: Value,
    finished: Value,
    automation: Value,
    releases: Value,
    work_index: Value,
    repos: Value,
    settings: Value,
}

fn load(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// The sample sidebar with the first workspace's review findings counted.
fn sidebar_with_feedback() -> Value {
    let mut sidebar = load(SIDEBAR);
    if let Some(row) = sidebar.pointer_mut("/workspaces/0") {
        set(row, "feedback", json!({"open": 3, "settled": 2}));
    }
    sidebar
}

/// The sample findings, on lines the sample diff changes.
fn feedback() -> Value {
    let mut feedback = load(FEEDBACK);
    for (index, line) in [21, 23, 19, 20, 22].into_iter().enumerate() {
        if let Some(item) = feedback.pointer_mut(&format!("/items/{index}")) {
            set(item, "file", json!("src/planner/retry.rs"));
            set(item, "line", json!(line));
        }
    }
    feedback
}

fn full() -> Views {
    Views {
        sidebar: sidebar_with_feedback(),
        armadas: load(ARMADAS_EMPTY),
        top: load(TOP),
        turns: load(TURNS),
        worklist: load(WORKLIST),
        prs: load(PRS),
        stats: load(STATS),
        requests: load(REQUESTS),
        proposals: load(PROPOSALS),
        review: load(REVIEW),
        local: load(LOCAL),
        apps: load(&APPS.replace(r#""w1""#, r#""ws1""#)),
        apps_usage: load(&APPS_USAGE.replace(r#""w1""#, r#""ws1""#)),
        procs: load(PROCS),
        milestones: milestones(),
        finished: load(FINISHED),
        automation: load(AUTOMATION),
        releases: load(RELEASES),
        work_index: load(WORK_INDEX),
        repos: load(REPOS),
        settings: load(SETTINGS),
    }
}

fn empty() -> Views {
    Views {
        sidebar: load(SIDEBAR_EMPTY),
        worklist: load(WORKLIST_EMPTY),
        prs: load(PRS_EMPTY),
        requests: load(REQUESTS_EMPTY),
        proposals: load(PROPOSALS_EMPTY),
        review: load(REVIEW_EMPTY),
        local: load(LOCAL_EMPTY),
        apps: load(APPS_EMPTY),
        apps_usage: json!({ "rows": [] }),
        milestones: json!({ "entries": [] }),
        finished: json!({ "rows": [] }),
        automation: json!({ "rows": [], "workspaces": [], "actions": [] }),
        releases: json!({ "releases": [] }),
        work_index: load(WORK_INDEX_EMPTY),
        repos: json!({ "repos": [] }),
        ..full()
    }
}

fn looping(views: &mut Views) {
    let item = |id: &str, status: &str| json!({"key": format!("app#{id}"), "repo": "app", "id": id, "title": "", "status": status});
    let mut waiting = item("2", "running");
    set(&mut waiting, "waiting", json!(true));
    let mut held = item("4", "pending");
    set(&mut held, "held", json!(true));
    let armada = json!({"name": "loop", "mode": "pr", "paused": false, "atOnce": 2,
        "items": [item("1", "running"), waiting, item("3", "pending"), held]});
    set(&mut views.armadas, "armadas", json!([armada]));
}

/// Serve `fixture`, and tag the sidebar rows of its items' workspaces; a held item's card is frozen.
fn armada(views: &mut Views, fixture: &str) {
    views.armadas = load(fixture);
    let members: Vec<(Value, Value, bool, Value, bool)> = rows(&views.armadas, "armadas")
        .iter()
        .flat_map(|armada| {
            let items = rows(armada, "items");
            let lost: Vec<Value> = items
                .iter()
                .filter(|item| {
                    matches!(
                        item.get("status").and_then(Value::as_str),
                        Some("stalled" | "dropped")
                    )
                })
                .filter_map(|item| item.get("key").cloned())
                .collect();
            items.into_iter().filter_map(move |item| {
                let member = json!({"name": armada.get("name"), "item": item.get("key")});
                let held = item.get("held") == Some(&Value::Bool(true));
                let blocker = item.pointer("/after/0").cloned().unwrap_or_default();
                let gone = lost.contains(&blocker);
                Some((item.get("workspace")?.clone(), member, held, blocker, gone))
            })
        })
        .collect();
    let mut cards = rows(&views.sidebar, "workspaces");
    for card in &mut cards {
        let Some((_, member, held, blocker, gone)) =
            members.iter().find(|(ws, ..)| card.get("ws") == Some(ws))
        else {
            continue;
        };
        set(card, "armada", member.clone());
        set(card, "state", card_state(*held));
        set(card, "iceboxed", json!(held));
        set(card, "blocked", json!(held));
        if *held {
            set(card, "group", json!("iceboxed"));
            let why = json!({"reason": "blocked", "armada": member.get("name"), "item": blocker, "gone": gone});
            set(card, "hold", why);
        } else if let Some(fields) = card.as_object_mut() {
            let was_waiting = fields
                .remove("hold")
                .is_some_and(|hold| hold.get("reason") == Some(&json!("blocked")));
            if was_waiting || fields.get("group") == Some(&json!("iceboxed")) {
                fields.insert("group".to_owned(), json!("waiting-for-input"));
            }
        }
    }
    set(&mut views.sidebar, "workspaces", Value::Array(cards));
    ticket_views(views);
}

/// Five armadas of two items each, every workspace implementing, so they all wait at one planet. Three lead with the
/// same repo, which only one of them gets to fly the race of.
fn armada_fleet(views: &mut Views) {
    let fleets = [
        ("atlas", "app"),
        ("borealis", "app"),
        ("cascade", "web"),
        ("dynamo", "api"),
        ("ember", "app"),
    ];
    let items: Vec<(&str, &str, u32, String)> = fleets
        .iter()
        .zip(0_u32..)
        .flat_map(|(&(name, repo), armada)| {
            [1_u32, 2].map(|item| {
                let id = armada.saturating_mul(10).saturating_add(item);
                (name, repo, id, format!("{name}-{item}"))
            })
        })
        .collect();
    let armadas: Vec<Value> = fleets
        .iter()
        .map(|&(name, _)| {
            let members: Vec<Value> = items
                .iter()
                .filter(|(of, ..)| *of == name)
                .map(|(_, repo, id, ws)| {
                    json!({"key": format!("{repo}#{id}"), "repo": repo, "id": id.to_string(), "title": "",
                        "status": "running", "workspace": ws})
                })
                .collect();
            json!({"name": name, "mode": "merge", "paused": false, "items": members})
        })
        .collect();
    let cards: Vec<Value> = items
        .iter()
        .map(|(name, repo, id, ws)| {
            let mut state = card_state(false);
            if let Some(progress) = state.get_mut("progress") {
                set(progress, "current", json!("implement"));
            }
            json!({"ws": ws, "item": id.to_string(), "state": state, "repos": [{"repo": repo}],
                "agent": {"state": "busy"}, "iceboxed": false, "blocked": false,
                "armada": {"name": name, "item": format!("{repo}#{id}")}})
        })
        .collect();
    set(&mut views.armadas, "armadas", Value::Array(armadas));
    set(&mut views.sidebar, "workspaces", Value::Array(cards));
}

/// What a member's armada card says of its agent and steps.
fn card_state(held: bool) -> Value {
    let (class, text) = if held {
        ("waiting", "blocked")
    } else {
        ("running", "working")
    };

    json!({"chips": [], "pending": [],
        "headline": {"key": class, "class": class, "glyph": "", "color": "", "text": text},
        "progress": {"cells": [], "current": "ci", "mergeable": false, "closed": false, "text": "ci", "bar": [],
            "steps": {"headline": "8 of 11 · ci", "done": 8, "total": 11, "list": []}}})
}

/// A ticket and a PR for the armada's items, so their cards carry a priority and a PR's state. The second item gets a
/// PR of its own while it runs.
fn ticket_views(views: &mut Views) {
    if let Some(second) = views.armadas.pointer_mut("/armadas/0/items/1")
        && second.get("status") == Some(&json!("running"))
    {
        set(second, "pr", json!(13));
    }
    for item in views
        .armadas
        .pointer_mut("/armadas")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(|armada| armada.get_mut("items")?.as_array_mut())
        .flatten()
    {
        if let Some(number) = item.get("pr").and_then(Value::as_u64)
            && item.get("prUrl").is_none()
        {
            let url = format!("https://github.com/acme/overbridge/pull/{number}");
            set(item, "prUrl", json!(url));
        }
    }
    let items: Vec<Value> = rows(&views.armadas, "armadas")
        .iter()
        .flat_map(|armada| rows(armada, "items"))
        .collect();
    let tickets = items.iter().map(|item| {
        json!({"repo": item.get("repo"), "id": item.get("id"), "title": item.get("title"), "url": "",
            "status": "todo", "labels": [], "blockedBy": [], "updatedAt": "2026-01-04T00:00:00Z", "priority": 1,
            "place": 2})
    });
    let pulls = items.iter().filter(|item| item.get("pr").is_some()).map(|item| {
        json!({"repo": "acme/overbridge", "number": item.get("pr"), "title": item.get("title"), "url": item.get("prUrl"),
            "author": "dev", "draft": false, "updatedAt": "2026-01-04T00:00:00Z", "ci": "failure",
            "decision": "CHANGES_REQUESTED", "mergeable": "MERGEABLE"})
    });
    let work = rows(&views.worklist, "rows").into_iter().chain(tickets);
    let prs = rows(&views.prs, "rows").into_iter().chain(pulls);
    let (work, prs) = (work.collect(), prs.collect());
    set(&mut views.worklist, "rows", Value::Array(work));
    set(&mut views.prs, "rows", Value::Array(prs));
}

/// Your own PRs: a ready one, a stack, a silenced draft and a failing one.
fn your_prs(views: &mut Views) {
    let row = |repo: &str, number: u64, title: &str, state: Value| {
        let mut row = json!({"repo": repo, "number": number, "title": title,
            "url": format!("https://example.test/{repo}/pull/{number}"), "author": "dev", "draft": false,
            "updatedAt": "2026-01-04T00:00:00Z", "head": "abc", "ci": "success", "mergeable": "MERGEABLE",
            "mergeState": "CLEAN"});
        if let (Some(row), Value::Object(state)) = (row.as_object_mut(), state) {
            row.extend(state);
        }
        row
    };
    let rows = [
        row(
            "app",
            41,
            "Retry rate limited fetches",
            json!({"decision": "APPROVED", "decor": {"fields": {"size": "S"}}}),
        ),
        row(
            "app",
            42,
            "Read the server's delay",
            json!({"branch": "feat/delay", "base": "main",
            "decor": {"fields": {"size": "XL"}, "badges": [{"text": "hot"}]}}),
        ),
        row(
            "app",
            43,
            "Back off between retries",
            json!({"branch": "feat/backoff", "base": "feat/delay"}),
        ),
        row(
            "api",
            9,
            "Page the audit log",
            json!({"draft": true, "silenced": true}),
        ),
        row(
            "api",
            12,
            "Cache the schema",
            json!({"ci": "failure", "failing": ["lint"]}),
        ),
    ];
    set(&mut views.prs, "rows", Value::Array(rows.into()));
    set(&mut views.prs, "columns", json!(["size"]));
}

fn held_review() -> Value {
    let mut held = load(HELD);
    set(&mut held, "slug", json!("app"));
    set(&mut held, "newCommits", json!(false));
    if let Some(findings) = held
        .pointer_mut("/held/findings")
        .and_then(Value::as_array_mut)
    {
        for (finding, line) in findings.iter_mut().zip([21, 23]) {
            set(finding, "file", json!("src/planner/retry.rs"));
            set(finding, "line", json!(line));
        }
    }
    held
}

pub(crate) fn set(value: &mut Value, key: &str, new: Value) {
    if let Some(map) = value.as_object_mut() {
        map.insert(key.to_owned(), new);
    }
}

fn queue_over(window: &str) -> Value {
    let mut queue = load(CHECKS_QUEUE);
    let span: Option<u64> = match window {
        "1h" => Some(3_600_000),
        "24h" => Some(86_400_000),
        "7d" => Some(604_800_000),
        _ => None,
    };
    if let Some((span, trends)) = span.zip(queue.get_mut("trends"))
        && let Some(to) = trends.get("to").and_then(Value::as_u64)
    {
        set(trends, "from", json!(to.saturating_sub(span)));
    }
    queue
}

fn rows(value: &Value, key: &str) -> Vec<Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// At any depth.
fn replace_text(value: &mut Value, keys: &[&str], text: &str) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map.iter_mut() {
                if inner.is_string() && keys.contains(&key.as_str()) {
                    *inner = Value::String(text.to_owned());
                } else {
                    replace_text(inner, keys, text);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                replace_text(item, keys, text);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

fn each_view(views: &mut Views, apply: impl Fn(&mut Value)) {
    for value in [
        &mut views.sidebar,
        &mut views.top,
        &mut views.turns,
        &mut views.worklist,
        &mut views.prs,
        &mut views.requests,
        &mut views.proposals,
        &mut views.review,
    ] {
        apply(value);
    }
}

/// `name` gives each copy its number-bearing name.
fn repeat(templates: &[Value], count: u32, name: impl Fn(u32, &mut Value)) -> Vec<Value> {
    (0..count)
        .filter_map(|number| {
            let slot = usize::try_from(number).ok()?.checked_rem(templates.len())?;
            let mut item = templates.get(slot)?.clone();
            name(number, &mut item);
            Some(item)
        })
        .collect()
}

fn many(views: &mut Views) {
    let workspaces = repeat(&rows(&views.sidebar, "workspaces"), MANY, |number, item| {
        set(item, "ws", json!(format!("ws-{number:02}")));
    });
    set(&mut views.sidebar, "workspaces", Value::Array(workspaces));
    let prs = repeat(&rows(&views.prs, "rows"), MANY / 2, |number, item| {
        set(item, "number", json!(100_u32.saturating_add(number)));
        set(
            item,
            "title",
            json!(format!("feat: change number {number}")),
        );
    });
    set(&mut views.prs, "rows", Value::Array(prs));
    let items = repeat(&rows(&views.worklist, "rows"), MANY / 2, |number, item| {
        set(item, "id", json!(number.to_string()));
        set(item, "title", json!(format!("work item {number}")));
    });
    set(&mut views.worklist, "rows", Value::Array(items));
}

fn review_workspace(views: &mut Views) {
    let mut workspaces = rows(&views.sidebar, "workspaces");
    if let Some(mut card) = workspaces.first().cloned() {
        set(&mut card, "ws", json!(REVIEW_WS));
        set(&mut card, "title", json!("Review app#7"));
        set(&mut card, "review", json!(true));
        workspaces.push(card);
    }
    set(&mut views.sidebar, "workspaces", Value::Array(workspaces));
}

fn waiting(views: &mut Views) {
    let mut workspaces = rows(&views.sidebar, "workspaces");
    for item in &mut workspaces {
        set(
            item,
            "agent",
            json!({"state": "waiting", "since": 1_759_999_991_000_u64, "tool": "Bash"}),
        );
    }
    set(&mut views.sidebar, "workspaces", Value::Array(workspaces));
}

fn login_expired(views: &mut Views) {
    let cards = (1..).zip(LOGGED_OUT).map(|(number, (ws, title))| {
        let mut card = group_row(number, LOGIN_ROW);
        set(&mut card, "ws", json!(ws));
        set(&mut card, "title", json!(title));

        card
    });
    let cards = cards.collect();
    set(&mut views.sidebar, "workspaces", cards);
}

fn ci_failing(views: &mut Views) {
    let mut prs = rows(&views.prs, "rows");
    for row in &mut prs {
        set(row, "ci", json!("failure"));
        set(row, "failing", json!(["lint", "unit tests"]));
        set(row, "mergeable", json!("CONFLICTING"));
        set(row, "decision", json!("CHANGES_REQUESTED"));
    }
    if let Some(mut merged) = prs.first().cloned() {
        set(&mut merged, "number", json!(9));
        set(&mut merged, "merged", json!(true));
        set(&mut merged, "ci", json!("success"));
        set(&mut merged, "failing", json!([]));
        prs.push(merged);
    }
    set(&mut views.prs, "rows", Value::Array(prs));
}

/// Group key, agent state, headline key, headline words, question of a waiting item.
type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Option<(&'static str, &'static str)>,
);

#[rustfmt::skip]
const REQUEST_ROW: Row = ("requests", "idle", "pending.request", "1 request", Some(("request", "Run the migration?")));

#[rustfmt::skip]
const LOGIN_ROW: Row = ("paused", "login", "pending.login", "login expired", Some(("login", "run /login in any agent")));

const LOGGED_OUT: [(&str, &str); 3] = [
    ("checkout-totals", "Round checkout totals once"),
    ("search-index", "Rebuild the search index"),
    ("flaky-upload", "Fix the flaky upload test"),
];

#[rustfmt::skip]
const GROUPS: [Row; 18] = [
    ("comment-proposals", "idle", "pending.comments", "2 comment proposals", Some(("comment-approval", "Approve 2 comments?"))),
    ("waiting-for-input", "waiting", "pending.question", "asks a question", Some(("question", "Keep the old flag?"))),
    ("plan-to-approve", "waiting", "pending.plan", "plan to approve", Some(("plan-approval", "Approve the plan?"))),
    ("requests", "idle", "pending.request", "1 request", Some(("request", "Run the migration?"))),
    ("stuck", "idle", "pending.stuck", "stuck", Some(("stuck-failure", "the same test failed 3 times"))),
    ("review-ready", "done", "pending.review", "ready to review", Some(("review-to-read", "split the parser in two"))),
    ("ci-failing", "idle", "failure.ci", "CI failing · lint", None),
    ("conflict", "idle", "failure.conflict", "conflicts with main", None),
    ("changes-requested", "idle", "failure.changes", "changes requested", None),
    ("burning-tokens", "busy", "run.working", "implementing", None),
    ("waiting-on-checks", "idle", "wait.check", "waiting on checks", None),
    ("waiting-on-ci", "idle", "run.ci", "CI running", None),
    ("waiting-on-others", "idle", "wait.review", "waiting on review", None),
    ("idle", "idle", "rest.idle", "idle", None),
    ("done", "done", "rest.merged", "merged", None),
    ("paused", "idle", "rest.paused", "paused", None),
    ("local-review", "idle", "rest.paused", "local review", None),
    ("iceboxed", "idle", "rest.idle", "iceboxed", None),
];

fn held(since: u64) -> Value {
    json!({"reason": "blocked", "since": since, "pr": {"slug": "acme/app", "number": 7}})
}

fn group_row(number: u64, row: Row) -> Value {
    let (group, agent, key, text, ask) = row;
    let since = 1_759_999_000_000_u64.saturating_add(number);
    let pending: Vec<Value> = ask
        .iter()
        .map(|(kind, detail)| json!({"kind": kind, "count": 1, "since": since, "detail": detail}))
        .collect();
    let cells: Vec<&str> = ["done", "running", "pending"]
        .into_iter()
        .flat_map(|cell| std::iter::repeat_n(cell, if cell == "pending" { 10 } else { 3 }))
        .collect();

    let steps = (group == "waiting-for-input").then(refused_steps);

    json!({
        "ws": group,
        "agent": {"state": agent, "since": since},
        "repos": [{"repo": "app", "branch": format!("feat/{number}-x"), "pr": number}],
        "iceboxed": group == "iceboxed",
        "hold": (group == "iceboxed").then(|| held(since)),
        "blocked": false,
        "group": group,
        "waitingSince": since,
        "title": format!("work item in {group}"),
        "item": format!("#{number}"),
        "priority": {"name": "normal", "icon": "\u{f070b}"},
        "context": {"pct": number.saturating_mul(6), "compacted": number == 1},
        "state": {
            "headline": {"key": key, "class": key.split('.').next(), "glyph": "", "color": "", "text": text},
            "chips": [],
            "pending": pending,
            "progress": {
                "cells": cells,
                "current": "check",
                "mergeable": false,
                "closed": false,
                "text": "check",
                "bar": [],
                "steps": steps,
            },
        },
    })
}

fn refused_steps() -> Value {
    json!({
        "headline": "1 of 3 · checks", "done": 1, "total": 3, "current": "checks",
        "list": [
            {"key": "implement", "label": "implement", "state": "done"},
            {"key": "checks", "label": "checks", "state": "running", "checks": [
                {"command": "cargo clippy -p app", "passed": true},
                {"command": "cargo test --workspace", "passed": false, "refused": true},
            ]},
            {"key": "ci", "label": "CI", "state": "pending"},
        ],
    })
}

fn groups(views: &mut Views) {
    let workspaces = (1..)
        .zip(GROUPS)
        .map(|(number, row)| group_row(number, row));
    set(&mut views.sidebar, "workspaces", workspaces.collect());
    // one card with a long title and a stack over two repos
    let mut all = rows(&views.sidebar, "workspaces");
    if let Some(card) = all.get_mut(2) {
        set(card, "title", json!(LONG_TEXT));
        set(
            card,
            "repos",
            json!([
                {"repo": "app", "branch": "feat/3-x", "pr": 8, "stack": [7, 8, 9]},
                {"repo": "web", "branch": "feat/3-x", "pr": 41},
            ]),
        );
    }
    // a draft-only workspace past `icebox.idle-days`
    if let Some(card) = all
        .iter_mut()
        .find(|card| card["ws"] == "comment-proposals")
    {
        set(card, "idleDays", json!(21));
    }
    set(&mut views.sidebar, "workspaces", Value::Array(all));
}

fn header_cards(views: &mut Views) {
    let card = rows(&views.sidebar, "workspaces").first().cloned();
    let cards = HEADERS.iter().filter_map(|(name, _)| {
        let mut card = card.clone()?;
        set(&mut card, "ws", json!(name));

        Some(card)
    });
    let cards = cards.collect();
    set(&mut views.sidebar, "workspaces", cards);
}

/// The request kinds that are still open, counted on `ws1`'s card.
fn demo(views: &mut Views) {
    views.requests = load(REQUEST_KINDS);
    let open = rows(&views.requests, "rows").len();
    let mut cards = rows(&views.sidebar, "workspaces");
    if let Some(card) = cards.first_mut() {
        let state = group_row(1, REQUEST_ROW).get("state").cloned();
        set(card, "state", state.unwrap_or_default());
        set(card, "group", json!("requests"));
        count_requests(card, open);
    }
    set(&mut views.sidebar, "workspaces", Value::Array(cards));
}

fn handed(views: &mut Views) {
    demo(views);
    let rows = vec![
        handed_row("a1", "pending", "gcloud auth login", &json!({})),
        handed_row(
            "b2",
            "running",
            "aws sso login --profile dev",
            &json!({
                "output": ["Attempting to open your default browser.", "Then enter the code: QXNP-FLRT"],
                "link": "https://device.sso.eu-west-1.amazonaws.com/",
            }),
        ),
    ];
    set(&mut views.requests, "rows", Value::Array(rows));
}

fn handed_row(id: &str, status: &str, line: &str, run: &Value) -> Value {
    let argv: Vec<String> = line
        .split(' ')
        .enumerate()
        .map(|(at, arg)| format!("[{at}] \"{arg}\""))
        .collect();
    let mut handed = json!({ "whyYou": "It opens your browser and waits for you to sign in." });
    if let (Some(into), Some(from)) = (handed.as_object_mut(), run.as_object()) {
        into.extend(from.clone());
    }

    json!({
        "id": id,
        "ws": "ws1",
        "argv": line.split(' ').collect::<Vec<_>>(),
        "cwd": "/w/ws1/app",
        "why": "I need a signed-in session to read the pipeline.",
        "tainted": false,
        "taint": [],
        "createdAt": 1_760_000_000_000_u64,
        "expiresAt": 4_000_000_000_000_u64,
        "timeoutMs": 600_000,
        "status": status,
        "digest": format!("digest-{id}"),
        "shown": {
            "heading": "command (exact argv, run with no shell):",
            "argv": argv,
            "line": format!("\"{line}\""),
            "cwd": "/w/ws1/app",
            "ws": "ws1",
            "origin": [],
            "why": "I need a signed-in session to read the pipeline.",
            "reaches": "not stated",
            "undo": "not stated",
            "waiting": "Claude is paused",
            "handed": handed,
        }
    })
}

/// Sets the open requests a card with a request entry shows, dropping the entry at none. False for a card without one.
pub(crate) fn count_requests(card: &mut Value, open: usize) -> bool {
    let Some(pending) = card
        .pointer_mut("/state/pending")
        .and_then(Value::as_array_mut)
    else {
        return false;
    };
    let Some(at) = pending.iter().position(|entry| entry["kind"] == "request") else {
        return false;
    };
    if open == 0 {
        pending.remove(at);
        set(card, "group", json!("burning-tokens"));
    } else if let Some(entry) = pending.get_mut(at) {
        set(entry, "count", json!(open));
    }
    let text = match open {
        0 => "implementing".to_owned(),
        1 => "1 request".to_owned(),
        many => format!("{many} requests"),
    };
    if let Some(headline) = card.pointer_mut("/state/headline") {
        set(headline, "text", json!(text));
        if open == 0 {
            set(headline, "key", json!("run.working"));
            set(headline, "class", json!("run"));
        }
    }

    true
}

pub(crate) fn bare_top() -> Value {
    HEADERS
        .iter()
        .find(|(name, _)| *name == "bare")
        .map_or(Value::Null, |(_, top)| load(top))
}

/// The first two agents that need the user are still attaching.
fn restoring(views: &mut Views) {
    groups(views);
    let pending: Vec<Value> = rows(&views.sidebar, "workspaces")
        .iter()
        .filter_map(|row| row.get("ws").cloned())
        .take(2)
        .collect();
    let restore = json!({
        "done": 13, "total": 15, "current": pending.first(), "pending": pending,
    });
    set(&mut views.sidebar, "restore", restore);
}

fn reply(body: &Value) -> Reply {
    Reply {
        status: 200,
        body: body.to_string(),
    }
}

const MILESTONE_NEWEST_MS: u64 = 1_798_560_000_000;

/// The milestone log, at constant times.
/// The titles of the workspaces the Perf and Audit fixtures name.
fn labels() -> Value {
    let mut labels = load(LABELS);
    if let Some(named) = labels.pointer_mut("/labels") {
        for (ws, title) in [
            ("alpha", "Fix the login redirect"),
            ("beta", "Add dark mode"),
            ("w1", "Speed up the search index"),
            ("w2", "Close the menu on escape"),
            ("w9", "Retire the old export endpoint"),
        ] {
            set(named, ws, json!(title));
        }
    }

    labels
}

fn milestones() -> Value {
    let entry = |minutes: u64,
                 kind: &str,
                 number: u64,
                 title: &str,
                 ws: Option<&str>,
                 by: Option<&str>| {
        json!({
            "atMs": MILESTONE_NEWEST_MS.saturating_sub(minutes.saturating_mul(60_000)), "kind": kind, "repo": "owner/app",
            "number": number, "title": title, "url": format!("https://github.com/owner/app/pull/{number}"),
            "ws": ws, "by": by,
        })
    };

    json!({"entries": [
        entry(3, "approved", 41, "feat: saved filters", Some("ws1"), Some("alice")),
        entry(9, "pushed", 44, "feat: saved filters", Some("ws1"), None),
        entry(26, "review-requested", 52, "fix: retry the upload", None, Some("bob")),
        entry(95, "merged", 38, "chore: bump the toolchain", None, None),
        entry(180, "opened", 41, "feat: saved filters", Some("ws1"), None),
    ]})
}

/// Workspace-scoped views are served once per sidebar workspace.
fn serve(views: &Views) -> Table {
    let mut table = Table::new();
    let mut put = |path: String, body: &Value| table.insert(path, reply(body));
    put(
        ACTION_PATH.to_owned(),
        &json!({"id": "fixture", "status": "ok", "output": "backed up app: backup/ws1/9f2c4e1ab07d\nremoved ws1", "error": ""}),
    );
    put("/view/sidebar".to_owned(), &views.sidebar);
    put("/view/apps".to_owned(), &views.apps);
    put("/view/components".to_owned(), &load(COMPONENTS));
    put("/view/worklist".to_owned(), &views.worklist);
    put("/view/bindings".to_owned(), &load(BINDINGS));
    put("/view/prs/prs".to_owned(), &views.prs);
    put("/view/prs/reviews".to_owned(), &reviews_of(&views.prs));
    put(format!("/view/held/{REVIEW_WS}"), &held_review());
    put(
        "/view/pr-diff".to_owned(),
        &json!({"repos": [{"repo": "app", "diff": DIFF_PATCH}]}),
    );
    put("/view/pr-threads".to_owned(), &review_threads());
    put("/view/stats".to_owned(), &views.stats);
    for window in PERF_WINDOWS {
        let mut perf = load(PERF);
        set(&mut perf, "window", json!(window));
        put(format!("/view/perf/{window}"), &perf);
    }
    put("/view/perf/checks".to_owned(), &load(CHECK_QUEUE));
    put("/view/requests".to_owned(), &views.requests);
    put("/view/labels".to_owned(), &labels());
    put("/view/proposals".to_owned(), &views.proposals);
    put(ARMADAS_PATH.to_owned(), &views.armadas);
    put("/view/milestones".to_owned(), &views.milestones);
    put(format!("{ARMADAS_PATH}/night"), &load(ARMADA_SUMMARY));
    put("/view/review".to_owned(), &views.review);
    put("/view/apps-usage".to_owned(), &views.apps_usage);
    put("/view/procs".to_owned(), &views.procs);
    put("/view/tasks/ws1".to_owned(), &load(TASKS));
    put("/view/inbox/ws1".to_owned(), &load(INBOX));
    put("/view/feedback/ws1".to_owned(), &feedback());
    put("/view/ws-checks/ws1".to_owned(), &load(WS_CHECKS));
    put("/view/checks/queue".to_owned(), &load(CHECKS_QUEUE));
    put("/view/checks/runs".to_owned(), &load(CHECKS_RUNS));
    put("/view/checks/targets".to_owned(), &load(CHECKS_TARGETS));
    put("/view/checks/commands".to_owned(), &load(CHECKS_COMMANDS));
    for window in ["1h", "24h", "7d", "all"] {
        let mut targets = load(CHECKS_TARGETS);
        set(&mut targets, "window", json!(window));
        put(format!("/view/checks/targets/{window}"), &targets);
        let mut commands = load(CHECKS_COMMANDS);
        set(&mut commands, "window", json!(window));
        put(format!("/view/checks/commands/{window}"), &commands);
        let mut runs = load(CHECKS_RUNS);
        set(&mut runs, "window", json!(window));
        put(format!("/view/checks/runs/{window}"), &runs);
        put(format!("/view/checks/queue/{window}"), &queue_over(window));
    }
    for view in ["bash", "repl", "tools"] {
        let mut calls = load(CHECKS_CALLS);
        set(&mut calls, "view", json!(view));
        put(format!("/view/checks/{view}"), &calls);
    }
    // the window asks under its default filters
    for path in ["/view/automation", "/view/automation/24h~~~~"] {
        put(path.to_owned(), &views.automation);
    }
    put("/view/releases".to_owned(), &views.releases);
    put("/view/work-index".to_owned(), &views.work_index);
    put("/view/settings".to_owned(), &views.settings);
    put("/view/repos".to_owned(), &views.repos);
    put("/view/checkout/web".to_owned(), &load(CHECKOUT));
    serve_workspaces(views, &mut table);
    serve_artifacts(views, &mut table);
    serve_finished(views, &mut table);
    table
}

/// The finished list, and each listed workspace's summary and turns.
fn serve_finished(views: &Views, table: &mut Table) {
    table.insert("/view/finished".to_owned(), reply(&views.finished));
    let turns = load(FINISHED_TURNS);
    for (index, row) in rows(&views.finished, "rows").into_iter().enumerate() {
        let Some(ws) = row.get("ws").and_then(Value::as_str) else {
            continue;
        };
        let mut summary = load(FINISHED_SUMMARY);
        if let (Some(summary), Some(row)) = (summary.as_object_mut(), row.as_object()) {
            summary.remove("title");
            summary.extend(row.clone());
            // the picked row can start again; the others show why they cannot
            if index == 0 {
                summary.insert("restart".to_owned(), json!({}));
            }
        }
        table.insert(format!("/view/finished/{ws}"), reply(&summary));
        table.insert(format!("/view/finished-turns/{ws}"), reply(&turns));
        table.insert(format!("/view/finished-diff/{ws}"), reply(&finished_diff()));
        serve_turns(ws, &turns, table);
    }
}

fn serve_turns(ws: &str, turns: &Value, table: &mut Table) {
    let started = rows(turns, "turns");
    for at in started.iter().filter_map(|turn| turn.get("at")?.as_u64()) {
        let mut text = load(FINISHED_TURN);
        set(&mut text, "at", json!(at));
        table.insert(format!("/view/finished-turn/{ws}/{at}"), reply(&text));
    }
}

/// A message-stream agent asks to leave plan mode with the plan the artifacts list first.
fn plan_waits(views: &mut Views) {
    if let Some(rows) = views.requests.get_mut("rows").and_then(Value::as_array_mut) {
        rows.push(json!({
            "id": "chat:ws1:plan", "ws": "ws1", "argv": [], "cwd": "/", "why": "", "tainted": false,
            "taint": [], "createdAt": 0, "expiresAt": 4_102_444_800_000_u64, "status": "pending",
            "digest": "plan", "kind": "prompt",
            "prompt": {"request": "plan", "plan": "# Saved filters\n\nOne store owns them.\n\tIndented."},
        }));
    }
}

/// What a finished workspace changed: a merged layer, and one that cannot be read.
fn finished_diff() -> Value {
    json!({ "repos": [
        {
            "repo": "app #41",
            "diff": concat!(
                "diff --git a/src/filter.rs b/src/filter.rs\n",
                "--- a/src/filter.rs\n+++ b/src/filter.rs\n",
                "@@ -1,3 +1,4 @@\n pub struct Filter {\n-    name: String,\n",
                "+    pub name: String,\n+    pub query: String,\n }\n",
                "diff --git a/src/store.rs b/src/store.rs\n",
                "new file mode 100644\n--- /dev/null\n+++ b/src/store.rs\n",
                "@@ -0,0 +1,2 @@\n+mod filter;\n+pub use filter::Filter;\n",
            ),
        },
        { "repo": "web saved-filters", "diff": "", "error": "No pull request, and the branch is gone" },
    ] })
}

/// The artifacts views: the frozen rows belong to the first workspace, the others have none.
fn serve_artifacts(views: &Views, table: &mut Table) {
    let mut listed = rows(&load(ARTIFACTS), "artifacts");
    for row in &mut listed {
        set(row, "ws", json!("ws1"));
    }
    for item in rows(&views.sidebar, "workspaces") {
        let Some(ws) = item.get("ws").and_then(Value::as_str) else {
            continue;
        };
        let own: Vec<&Value> = listed.iter().filter(|row| row["ws"] == ws).collect();
        for row in &own {
            let Some(id) = row["id"].as_str() else {
                continue;
            };
            let mut one = (*row).clone();
            if one.get("text").is_none() {
                set(
                    &mut one,
                    "text",
                    json!("# cargo test · failed (exit 101)\n\n41 passed, 1 failed"),
                );
            }
            table.insert(
                format!("/view/artifacts/{ws}/{id}"),
                reply(&json!({ "artifacts": [one] })),
            );
        }
        table.insert(
            format!("/view/artifacts/{ws}"),
            reply(&json!({ "artifacts": own })),
        );
    }
    table.insert(
        "/view/artifacts".to_owned(),
        reply(&json!({ "artifacts": listed })),
    );
}

/// The views served once per sidebar workspace.
fn serve_workspaces(views: &Views, table: &mut Table) {
    let mut put = |path: String, body: &Value| table.insert(path, reply(body));
    for item in rows(&views.sidebar, "workspaces") {
        let Some(ws) = item.get("ws").and_then(Value::as_str) else {
            continue;
        };
        let headline = views
            .top
            .get("headline")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut top = views.top.clone();
        set(&mut top, "ws", json!(ws));
        set(&mut top, "headline", json!(format!("{ws}: {headline}")));
        let mut turns = views.turns.clone();
        set(&mut turns, "ws", json!(ws));
        let settings = json!({
            "model": {"value": "opus", "source": "workspace", "base": "sonnet"},
            "effort": {"value": "high", "source": "role"},
        });
        let agent = json!({"ws": ws, "agent": item.get("agent"), "turn": item.get("turn"), "settings": settings});
        put(format!("/view/top/{ws}"), &top);
        put(format!("/view/turns/{ws}"), &turns);
        put(format!("/view/agent/{ws}"), &agent);
        let mut local = views.local.clone();
        set(&mut local, "ws", json!(ws));
        put(format!("/view/local/{ws}"), &local);
        let mut menu = load(MENU);
        set(&mut menu, "ws", json!(ws));
        put(format!("/view/menu/{ws}"), &menu);
        put(
            format!("/view/diff/{ws}"),
            &json!({"repos": [{"repo": "app", "diff": DIFF_PATCH, "notes": item_notes()}]}),
        );
    }
}

/// The sample diff's one changed function, so the item list and hunk names have something to show.
fn item_notes() -> Value {
    json!({
        "files": [{
            "path": "src/planner/retry.rs",
            "hidden": false,
            "hunks": [{"blocks": [{}], "item": "fetch_with_retry"}],
            "items": [{"status": "changed", "name": "fetch_with_retry", "start": 18, "end": 25}],
        }],
        "counts": {"files": 1, "filesToRead": 1, "lines": 4, "linesToRead": 4, "hidden": []},
    })
}

/// Each workspace's diff again, with key changes marked on it.
fn serve_key_changes(views: &Views, table: &mut Table) {
    let risks = json!([
        {"repo": "app", "file": "src/planner/retry.rs", "lines": [20, 21], "why": "The wait now follows Retry-After"},
        {"repo": "app", "file": "src/planner/retry.rs", "lines": [22, 22], "why": "Jitter runs after the capped wait"},
    ]);
    let diff = reply(
        &json!({"repos": [{"repo": "app", "diff": DIFF_PATCH, "notes": item_notes()}], "risks": risks}),
    );
    for item in rows(&views.sidebar, "workspaces") {
        if let Some(ws) = item.get("ws").and_then(Value::as_str) {
            table.insert(format!("/view/diff/{ws}"), diff.clone());
        }
    }
}

fn served_with(views: &Views, add: fn(&Views, &mut Table)) -> Table {
    let mut served = serve(views);
    add(views, &mut served);
    served
}

fn serve_sdk_view(_views: &Views, table: &mut Table) {
    let path = format!("/view/chat/{}", chat::WS);
    table.insert(path, reply(&chat::read()));
    table.insert("/view/config/gui-chat".to_owned(), reply(&chat::section()));
}

/// Each workspace's diff again, with a routine change and one that matters, both judged.
fn serve_matters(views: &Views, table: &mut Table) {
    let judged = |matters: bool, rule: &str, why: &str| json!({"blocks": [{"judged": {"matters": matters, "rule": rule, "by": "agent", "why": why}}]});
    let notes = json!({
        "files": [{"path": "src/planner/retry.rs", "hidden": false, "hunks": [
            judged(false, "routine", "log wording"),
            judged(true, "errors", "honours Retry-After"),
        ]}],
        "counts": {"files": 1, "filesToRead": 1, "lines": 4, "linesToRead": 4, "hidden": []},
    });
    let diff = reply(&json!({"repos": [{"repo": "app", "diff": MATTERS_PATCH, "notes": notes}]}));

    table.extend(
        rows(&views.sidebar, "workspaces")
            .into_iter()
            .filter_map(|item| Some(format!("/view/diff/{}", item.get("ws")?.as_str()?)))
            .map(|path| (path, diff.clone())),
    );
    table.insert("/view/pr-diff".to_owned(), diff);
}

/// Gives each workspace a one-line change among unchanged items, with the file's text and item spans in its notes.
fn serve_signatures(views: &Views, table: &mut Table) {
    let item = |start: u32, end: u32, container: bool| json!({"start": start, "header": start, "end": end, "container": container});
    let source = json!({
        "lines": SIGNATURES_SOURCE.lines().collect::<Vec<_>>(),
        "items": [
            item(3, 19, true),
            item(4, 6, false),
            item(8, 10, false),
            item(12, 14, false),
            item(16, 18, false),
            item(21, 29, true),
            item(22, 24, false),
            item(26, 28, false),
        ],
    });
    let notes = json!({
        "files": [{"path": "src/planner/retry.rs", "hidden": false, "hunks": [], "source": source}],
        "counts": {"files": 1, "filesToRead": 1, "lines": 2, "linesToRead": 2, "hidden": []},
    });
    let diff =
        reply(&json!({"repos": [{"repo": "app", "diff": SIGNATURES_PATCH, "notes": notes}]}));
    table.extend(
        rows(&views.sidebar, "workspaces")
            .into_iter()
            .filter_map(|item| Some(format!("/view/diff/{}", item.get("ws")?.as_str()?)))
            .map(|path| (path, diff.clone())),
    );
}

/// Each workspace's diff again, with the changed file's text in its notes.
fn serve_file_texts(views: &Views, table: &mut Table) {
    let notes = json!({
        "files": [{"path": "src/planner/retry.rs", "hidden": false, "hunks": [], "text": patched_source()}],
        "counts": {"files": 1, "filesToRead": 1, "lines": 4, "linesToRead": 4, "hidden": []},
    });
    let diff = reply(&json!({"repos": [{"repo": "app", "diff": DIFF_PATCH, "notes": notes}]}));
    table.extend(
        rows(&views.sidebar, "workspaces")
            .into_iter()
            .filter_map(|item| Some(format!("/view/diff/{}", item.get("ws")?.as_str()?)))
            .map(|path| (path, diff.clone())),
    );
}

/// The PR list as the Reviews screen reads it, its first row held for review.
fn reviews_of(prs: &Value) -> Value {
    let mut reviews = prs.clone();
    set(&mut reviews, "kind", json!("reviews"));
    if let Some(first) = reviews.pointer_mut("/rows/0") {
        set(
            first,
            "review",
            json!({"ws": REVIEW_WS, "status": "ready", "kept": 1, "held": 2, "look": 1}),
        );
    }
    reviews
}

fn review_threads() -> Value {
    let said = |author: &str, body: &str| json!({"author": author, "bot": false, "at": "2026-12-01T10:00:00Z", "body": body});
    json!({"cut": false, "threads": [
        {"id": "PRRT_open", "path": "src/planner/retry.rs", "line": 20, "old": false,
         "resolved": false, "outdated": false, "comments": [
            said("priya", "Cap this before jitter is added, or the wait can pass MAX_WAIT."),
            said("sam", "Moving the cap."),
        ]},
        {"id": "PRRT_done", "path": "src/planner/retry.rs", "line": 19, "old": false,
         "resolved": true, "outdated": false, "comments": [said("lee", "Name this reply.")]},
    ]})
}

/// Every view answers `status` with `message`.
fn failing(status: u16, message: &str) -> Table {
    let mut table = Table::new();
    let body = json!({ "error": message }).to_string();
    for path in [
        "/view/sidebar",
        "/view/apps",
        "/view/apps-usage",
        "/view/components",
        "/view/worklist",
        "/view/bindings",
        "/view/prs/prs",
        "/view/prs/reviews",
        "/view/pr-diff",
        "/view/pr-threads",
        "/view/stats",
        "/view/releases",
        "/view/work-index",
        "/view/finished",
        "/view/automation",
        "/view/automation/24h~~~~",
        "/view/perf/1h",
        "/view/perf/24h",
        "/view/perf/7d",
        "/view/perf/all",
        "/view/perf/checks",
        "/view/requests",
        "/view/proposals",
        "/view/armadas",
        "/view/repos",
        "/view/artifacts/ws1",
        "/view/review",
        "/view/apps",
        "/view/procs",
        "/view/checks/queue",
        "/view/top/ws1",
        "/view/turns/ws1",
        "/view/agent/ws1",
        "/view/local/ws1",
        "/view/menu/ws1",
        "/view/diff/ws1",
    ] {
        table.insert(
            path.to_owned(),
            Reply {
                status,
                body: body.clone(),
            },
        );
    }
    table
}

fn stuck(views: &Views) -> Table {
    let mut menu = load(MENU);
    set(&mut menu, "ws", json!("ws1"));
    if let Some(pr) = menu.pointer_mut("/prs/0") {
        set(pr, "watch", json!("stuck"));
        set(pr, "flagged", json!({"nudges": 3, "about": "auth-tests"}));
    }
    let inbox = json!({"ws": "ws1", "handled": 2, "events": [
        {"category": "check-result", "summary": "cargo test: 2 failed", "ageSecs": 5400, "read": false,
            "stuck": true, "id": "check-1", "atMs": NEVER_REACHED_MS, "body": "auth-tests failed.",
            "sender": "check-queue"},
        {"category": "info", "summary": "Nudge 3 of 3: auth-tests", "ageSecs": 600, "read": false,
            "stuck": false, "id": "nudge-3", "atMs": NEVER_REACHED_MS + 4_800_000,
            "body": "The checks still fail. Fix them and push.", "sender": "watch",
            "why": "It was at rest, and #7 still needed failing checks: auth-tests"},
    ]});
    let mut served = serve(views);
    served.insert("/view/menu/ws1".to_owned(), reply(&menu));
    served.insert("/view/inbox/ws1".to_owned(), reply(&inbox));
    served.insert(
        ACTION_PATH.to_owned(),
        reply(&json!({"id": "fixture", "status": "ok", "output": "", "error": ""})),
    );

    served
}

const NEVER_REACHED_MS: u64 = 1_800_000_000_000;

pub(crate) fn table(scenario: Scenario) -> Table {
    let mut views = full();
    match scenario {
        Scenario::Full
        | Scenario::Finished
        | Scenario::Audit
        | Scenario::Changelog
        | Scenario::Checks
        | Scenario::Perf
        | Scenario::Work
        | Scenario::Running => {}
        Scenario::HeldReview => review_workspace(&mut views),
        Scenario::Handed => handed(&mut views),
        Scenario::SharedBrowser => {
            if let Some(apps) = views.apps.as_object_mut() {
                apps.insert("browserDrive".to_owned(), json!(true));
            }
        }
        Scenario::Bench => {
            many(&mut views);
            let mut served = serve(&views);
            serve_file_texts(&views, &mut served);

            return served;
        }
        Scenario::KeyChanges => return served_with(&views, serve_key_changes),
        Scenario::SdkView => return served_with(&views, serve_sdk_view),
        Scenario::Signatures => return served_with(&views, serve_signatures),
        Scenario::Matters => return served_with(&views, serve_matters),
        Scenario::Empty => views = empty(),
        Scenario::Many => many(&mut views),
        Scenario::Long => each_view(&mut views, |value| {
            replace_text(value, &TEXT_KEYS, LONG_TEXT);
        }),
        Scenario::Unicode => each_view(&mut views, |value| {
            replace_text(value, &TEXT_KEYS, UNICODE_TEXT);
        }),
        Scenario::Waiting => waiting(&mut views),
        Scenario::LoginExpired => login_expired(&mut views),
        Scenario::CiFailing => ci_failing(&mut views),
        Scenario::ActionFails => {
            let mut served = serve(&views);
            served.insert(ACTION_PATH.to_owned(), reply(&load(ACTION_FAILED)));

            return served;
        }
        Scenario::Errors => return failing(500, "the fixture server fails every read on purpose"),
        Scenario::OldServer => return failing(404, "not found"),
        Scenario::Offline => return Table::new(),
        Scenario::Groups | Scenario::Screensaver => groups(&mut views),
        Scenario::Prs => your_prs(&mut views),
        Scenario::ArmadaRunning => armada(&mut views, ARMADA_RUNNING),
        Scenario::ArmadaBlocked => armada(&mut views, ARMADA_BLOCKED),
        Scenario::ArmadaFinished => armada(&mut views, ARMADA_FINISHED),
        Scenario::LoopRunning => looping(&mut views),
        Scenario::ArmadaFleet => armada_fleet(&mut views),
        Scenario::Requests => views.requests = load(REQUEST_KINDS),
        Scenario::PlanApproval => plan_waits(&mut views),
        Scenario::Vacant => views.sidebar = load(SIDEBAR_EMPTY),
        Scenario::Restoring => restoring(&mut views),
        Scenario::Demo => {
            demo(&mut views);
            let mut served = serve(&views);
            served.insert(
                ACTION_PATH.to_owned(),
                reply(&json!({"id": "fixture", "status": "ok", "output": "", "error": ""})),
            );

            return served;
        }
        Scenario::Stuck => return stuck(&views),
        Scenario::Orchestrator => {
            let mut served = serve(&views);
            served.insert(
                "/view/agent/@root".to_owned(),
                reply(&json!({
                    "ws": "@root",
                    "agent": {"state": "idle"},
                    "settings": {
                        "model": {"value": "opus", "source": "role"},
                        "effort": {"value": "high", "source": "role"},
                    },
                    "context": {"pct": 31, "compacted": false},
                })),
            );

            return served;
        }
        Scenario::Headers => {
            header_cards(&mut views);
            let mut served = serve(&views);
            for (name, top) in HEADERS {
                served.insert(format!("/view/top/{name}"), reply(&load(top)));
            }
            served.insert(
                LOG_PATH.to_owned(),
                reply(&json!({"ok": true, "text": FAILED_LOG})),
            );

            return served;
        }
    }
    serve(&views)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn body(table: &Table, path: &str) -> Value {
        table
            .get(path)
            .and_then(|reply| serde_json::from_str(&reply.body).ok())
            .unwrap_or(Value::Null)
    }

    #[test]
    fn a_queue_windows_graphs_span_that_window() {
        let queue = body(&table(Scenario::Full), "/view/checks/queue/1h");
        let at = |key: &str| {
            queue
                .pointer(key)
                .and_then(Value::as_u64)
                .unwrap_or_default()
        };

        assert_eq!(at("/trends/to") - at("/trends/from"), 3_600_000);
    }

    const FULL_PATHS: &[&str] = &[
        "/v1/action",
        "/view/agent/ws1",
        "/view/agent/ws2",
        "/view/apps",
        "/view/apps-usage",
        "/view/armadas",
        "/view/armadas/night",
        "/view/artifacts",
        "/view/artifacts/ws1",
        "/view/artifacts/ws1/0d4a7b21",
        "/view/artifacts/ws1/1a2b3c4d",
        "/view/artifacts/ws1/7c2e9a10",
        "/view/artifacts/ws1/b41d07e3",
        "/view/artifacts/ws1/check-1789999000000-9f1c",
        "/view/artifacts/ws2",
        "/view/automation",
        "/view/automation/24h~~~~",
        "/view/bindings",
        "/view/checkout/web",
        "/view/checks/bash",
        "/view/checks/commands",
        "/view/checks/commands/1h",
        "/view/checks/commands/24h",
        "/view/checks/commands/7d",
        "/view/checks/commands/all",
        "/view/checks/queue",
        "/view/checks/queue/1h",
        "/view/checks/queue/24h",
        "/view/checks/queue/7d",
        "/view/checks/queue/all",
        "/view/checks/repl",
        "/view/checks/runs",
        "/view/checks/runs/1h",
        "/view/checks/runs/24h",
        "/view/checks/runs/7d",
        "/view/checks/runs/all",
        "/view/checks/targets",
        "/view/checks/targets/1h",
        "/view/checks/targets/24h",
        "/view/checks/targets/7d",
        "/view/checks/targets/all",
        "/view/checks/tools",
        "/view/components",
        "/view/diff/ws1",
        "/view/diff/ws2",
        "/view/feedback/ws1",
        "/view/finished",
        "/view/finished-diff/w1",
        "/view/finished-diff/w2",
        "/view/finished-diff/w3",
        "/view/finished/w1",
        "/view/finished/w2",
        "/view/finished/w3",
        "/view/held/app-review-7",
        "/view/inbox/ws1",
        "/view/labels",
        "/view/local/ws1",
        "/view/local/ws2",
        "/view/menu/ws1",
        "/view/menu/ws2",
        "/view/milestones",
        "/view/perf/1h",
        "/view/perf/24h",
        "/view/perf/7d",
        "/view/perf/all",
        "/view/perf/checks",
        "/view/pr-diff",
        "/view/pr-threads",
        "/view/procs",
        "/view/proposals",
        "/view/prs/prs",
        "/view/prs/reviews",
        "/view/releases",
        "/view/repos",
        "/view/requests",
        "/view/review",
        "/view/settings",
        "/view/sidebar",
        "/view/stats",
        "/view/tasks/ws1",
        "/view/top/ws1",
        "/view/top/ws2",
        "/view/turns/ws1",
        "/view/turns/ws2",
        "/view/work-index",
        "/view/worklist",
        "/view/ws-checks/ws1",
    ];

    #[test]
    fn the_full_scenario_serves_every_view_and_each_workspace() {
        let table = table(Scenario::Full);
        let (turns, paths): (Vec<&str>, Vec<&str>) = table
            .keys()
            .map(String::as_str)
            .partition(|path| path.starts_with("/view/finished-turn"));

        assert_eq!(turns.len(), 9);
        assert_eq!(paths, FULL_PATHS);
        assert_eq!(
            body(&table, "/view/top/ws2")["headline"],
            "ws2: ENG-1 do it"
        );
        assert_eq!(body(&table, "/view/prs/reviews")["kind"], "reviews");
    }

    #[test]
    fn a_bench_diff_carries_the_file_text_its_hunk_sits_in() {
        let diff = body(&table(Scenario::Bench), "/view/diff/ws-00");
        let text = &diff["repos"][0]["notes"]["files"][0]["text"];

        assert_eq!(
            [&text[17], &text[21]],
            ["for attempt in 0..MAX_RETRIES {", "    jitter().await;"]
        );
    }

    #[test]
    fn each_armada_scenario_serves_it_and_tags_its_workspaces() {
        for (scenario, second, frozen) in [
            (Scenario::ArmadaRunning, "running", false),
            (Scenario::ArmadaBlocked, "pending", true),
            (Scenario::ArmadaFinished, "merged", false),
        ] {
            let table = table(scenario);
            let armadas = body(&table, "/view/armadas");
            let card = body(&table, "/view/sidebar")["workspaces"][1].clone();

            assert_eq!(armadas["armadas"][0]["items"][1]["status"], second);
            assert_eq!(card["armada"]["item"], "overbridge#9");
            assert_eq!(card["blocked"] == true, frozen);
            assert_eq!(card["group"] == "iceboxed", frozen);
            assert_eq!(card["hold"]["gone"] == true, frozen);
            assert_eq!(card["state"]["progress"]["steps"]["total"], 11);
            let pulls = body(&table, "/view/prs/prs");
            assert!(
                pulls["rows"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().all(|row| row["url"].is_string()))
            );
        }
    }

    #[test]
    fn many_has_eighty_workspaces_with_distinct_names() {
        let table = table(Scenario::Many);
        let sidebar = body(&table, "/view/sidebar");
        let names: Vec<&str> = sidebar["workspaces"]
            .as_array()
            .map_or_default(|rows| rows.iter().filter_map(|row| row["ws"].as_str()).collect());

        assert_eq!(
            (names.len(), names.first(), names.last()),
            (80, Some(&"ws-00"), Some(&"ws-79"))
        );
        assert!(
            table.contains_key("/view/top/ws-79"),
            "each workspace has its own top view"
        );
    }

    #[test]
    fn long_and_unicode_text_replace_every_title() {
        let long = table(Scenario::Long);
        let unicode = table(Scenario::Unicode);

        assert_eq!(body(&long, "/view/worklist")["rows"][0]["title"], LONG_TEXT);
        assert_eq!(
            body(&unicode, "/view/sidebar")["workspaces"][0]["agent"]["goal"],
            UNICODE_TEXT
        );
    }

    #[test]
    fn ci_failing_adds_a_merged_pr_and_fails_the_rest() {
        let prs = body(&table(Scenario::CiFailing), "/view/prs/prs");
        let ci: Vec<&str> = prs["rows"]
            .as_array()
            .map_or_default(|rows| rows.iter().filter_map(|row| row["ci"].as_str()).collect());

        assert_eq!(ci, vec!["failure", "failure", "success"]);
        assert_eq!(prs["rows"][2]["merged"], true);
    }

    #[test]
    fn failure_scenarios_answer_one_status_everywhere_and_offline_serves_nothing() {
        let statuses =
            |scenario| -> Vec<u16> { table(scenario).values().map(|reply| reply.status).collect() };

        assert_eq!(statuses(Scenario::Errors), vec![500; 35]);
        assert_eq!(statuses(Scenario::OldServer), vec![404; 35]);
        assert_eq!(statuses(Scenario::Offline), Vec::<u16>::new());
    }

    #[test]
    fn groups_has_a_workspace_in_every_sidebar_group() {
        let sidebar = body(&table(Scenario::Groups), "/view/sidebar");
        let groups: Vec<&str> = sidebar["workspaces"].as_array().map_or_default(|rows| {
            rows.iter()
                .filter_map(|row| row["group"].as_str())
                .collect()
        });

        assert_eq!(
            groups,
            [
                "comment-proposals",
                "waiting-for-input",
                "plan-to-approve",
                "requests",
                "stuck",
                "review-ready",
                "ci-failing",
                "conflict",
                "changes-requested",
                "burning-tokens",
                "waiting-on-checks",
                "waiting-on-ci",
                "waiting-on-others",
                "idle",
                "done",
                "paused",
                "local-review",
                "iceboxed",
            ]
        );
    }

    #[test]
    fn headers_serves_a_different_top_to_each_case() {
        let table = table(Scenario::Headers);
        let prs: Vec<(String, usize)> = ["bare", "draft", "failing", "stacked", "repos"]
            .into_iter()
            .map(|ws| {
                let top = body(&table, &format!("/view/top/{ws}"));
                let links = top["links"].as_array();
                let count = links.map_or(0, |all| {
                    all.iter().filter(|link| link["pr"].is_object()).count()
                });

                (top["ws"].as_str().unwrap_or_default().to_owned(), count)
            })
            .collect();

        assert_eq!(
            prs,
            [
                ("bare", 0),
                ("draft", 1),
                ("failing", 1),
                ("stacked", 2),
                ("repos", 2)
            ]
            .map(|(ws, count)| (ws.to_owned(), count))
        );
    }

    #[test]
    fn requests_lists_each_kind_the_user_can_meet() {
        let requests = body(&table(Scenario::Requests), "/view/requests");
        let kinds: Vec<Value> = requests["rows"].as_array().map_or_default(|rows| {
            rows.iter()
                .map(|row| json!([row["status"], row["kind"], row["tainted"], row["expiresAt"]]))
                .collect()
        });

        assert_eq!(
            kinds,
            [
                json!(["pending", "permission", false, 4_102_444_800_000_u64]),
                json!(["manual", null, false, 4_102_444_800_000_u64]),
                json!(["pending", null, true, 4_102_444_800_000_u64]),
                json!(["pending", null, false, 1_760_000_060_000_u64]),
            ]
        );
    }

    #[test]
    fn the_waiting_plan_is_the_document_the_first_workspace_lists() {
        let table = table(Scenario::PlanApproval);
        let requests = body(&table, "/view/requests");
        let plan = requests["rows"]
            .as_array()
            .and_then(|rows| rows.iter().find_map(|row| row["prompt"]["plan"].as_str()));
        let listed = body(&table, "/view/artifacts/ws1/1a2b3c4d");

        assert_eq!(plan, listed["artifacts"][0]["text"].as_str());
    }

    #[test]
    fn the_armada_fleet_reads_as_five_armadas_of_two_workspaces() {
        let table = table(Scenario::ArmadaFleet);
        let sidebar: ob_proto::gui::Sidebar =
            serde_json::from_value(body(&table, "/view/sidebar")).expect("a sidebar");
        let armadas: ob_proto::gui::Armadas =
            serde_json::from_value(body(&table, "/view/armadas")).expect("armadas");

        assert_eq!(sidebar.workspaces.len(), 10);
        assert_eq!(
            armadas
                .armadas
                .iter()
                .map(|armada| armada.items.len())
                .collect::<Vec<_>>(),
            [2; 5]
        );
    }

    #[test]
    fn empty_has_no_workspaces_and_so_no_workspace_views() {
        let table = table(Scenario::Empty);

        assert_eq!(
            body(&table, "/view/sidebar")["workspaces"]
                .as_array()
                .map(Vec::len),
            Some(0)
        );
        assert!(
            !table.keys().any(|path| path.starts_with("/view/top/")),
            "no workspace views"
        );
    }
}
