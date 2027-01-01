//! Fixtures written where the panes read them must give the golden models; readers drop bad data.

use std::fs;
use std::path::Path;

use ob_request::{Limits, NewRequest, Store};
use ob_testkit::{fixture, read_json, temp_dir};
use ob_view::read::{Probe, Settings, ViewError, view_with};
use ob_view::worklist::{Facts, RowClass};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const NOW: u64 = 1_760_000_000_000;

type Res = Result<(), String>;

/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    value.get(key).ok_or_else(|| format!("no {key}"))
}

fn put(meta: &Path, rel: &str, body: &Value) -> Res {
    let file = meta.join(rel);

    fs::create_dir_all(file.parent().ok_or("no parent")?).map_err(|err| err.to_string())?;
    fs::write(&file, body.to_string()).map_err(|err| err.to_string())
}

fn work_index(meta: &Path) -> Result<Value, String> {
    let probe = Probe {
        now_ms: NOW,
        alive: &|_| false,
    };

    view_with(meta, "work-index", (probe, BOTS), &held(meta), &|_| {
        Facts::default()
    })
    .map_err(|err| err.to_string())
}

fn register_app(root: &Path, slug: &str) -> Res {
    let text = format!("[repos.app]\nurl = \"git@github.com:{slug}.git\"\n");

    fs::write(root.join("repos.toml"), text).map_err(|err| err.to_string())
}

fn stored(meta: &Path, name: &str) -> Option<std::sync::Arc<Value>> {
    fs::read_to_string(meta.join(name))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .map(std::sync::Arc::new)
}

/// The settings obd builds: the root's, with every provider's words.
fn settings(root: &Value) -> Settings {
    Settings {
        vocabulary: Some(ob_provider_all::PROVIDERS.vocabulary()),
        ..Settings::of(root, ob_provider_all::PROVIDERS.vocabulary())
    }
}

/// A view of `meta` with no root config, as obd reads it.
fn view(
    meta: &Path,
    path: &str,
    probe: Probe<'_>,
    bots: ob_prlist::Bots,
) -> Result<Value, ViewError> {
    view_with(meta, path, (probe, bots), &settings(&Value::Null), &|_| {
        Facts::default()
    })
}

fn held(meta: &Path) -> Settings {
    Settings {
        worklist: stored(meta, "worklist.json"),
        lists: ob_prlist::Lists {
            prs: stored(meta, "prlist-prs.json"),
            reviews: stored(meta, "prlist-reviews.json"),
        },
        tops: held_tops(meta),
        ..settings(&Value::Null)
    }
}

fn held_tops(meta: &Path) -> ob_view::read::Tops {
    fs::read_dir(meta.join("top"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let ws = entry.file_name().into_string().ok()?;
            let ws = ws.strip_suffix(".json")?.to_owned();

            Some((
                ws,
                stored(meta, &format!("top/{}", entry.file_name().to_str()?))?,
            ))
        })
        .collect()
}

fn get(meta: &Path, path: &str) -> Result<Value, ViewError> {
    view_with(
        meta,
        path,
        (
            Probe {
                now_ms: NOW,
                alive: &|_| false,
            },
            BOTS,
        ),
        &held(meta),
        &|_| Facts::default(),
    )
}

/// Golden models of older fields have no `state` cards.
fn plain(mut view: Value) -> Value {
    if let Some(rows) = view.get_mut("workspaces").and_then(Value::as_array_mut) {
        for row in rows {
            if let Some(fields) = row.as_object_mut() {
                fields.remove("state");
            }
        }
    }
    if let Some(fields) = view.as_object_mut() {
        fields.remove("state");
    }

    view
}

/// The checks as the PR list stores them, each repo as `owner/name`.
fn slugged(checks: &Value) -> Result<Value, String> {
    let mut rows = checks.as_array().ok_or("checks")?.clone();

    for row in &mut rows {
        let repo = field(row, "repo")?.as_str().ok_or("repo")?;
        let slug = format!("acme/{repo}");

        row.as_object_mut()
            .ok_or("row")?
            .insert("repo".to_owned(), json!(slug));
    }

    Ok(Value::Array(rows))
}

fn sidebar_world(meta: &Path) -> Res {
    let input = read_json(&fixture("gui-input").join("gui-sidebar.full.json"))?;

    put(meta, "state.json", field(&input, "state")?)?;

    for (ws, agent) in field(&input, "agents")?.as_object().ok_or("agents")? {
        let mut file = agent.clone();

        file.as_object_mut()
            .ok_or("agent")?
            .insert("at".to_owned(), field(agent, "since")?.clone());
        put(meta, &format!("agent/{ws}.json"), &file)?;
    }
    for (ws, turn) in field(&input, "turns")?.as_object().ok_or("turns")? {
        put(meta, &format!("agent/{ws}.turn.json"), turn)?;
    }
    for (ws, top) in field(&input, "tops")?.as_object().ok_or("tops")? {
        put(meta, &format!("top/{ws}.json"), top)?;
    }
    for (ws, context) in field(&input, "contexts")?.as_object().ok_or("contexts")? {
        let mut file = context.clone();

        file.as_object_mut()
            .ok_or("context")?
            .insert("at".to_owned(), serde_json::json!(1_760_000_000_000_u64));
        put(meta, &format!("context/{ws}.json"), &file)?;
    }
    put(meta, "limits.json", field(&input, "limits")?)?;
    put(meta, "main-ci.json", field(&input, "mains")?)?;
    put(
        meta,
        "prlist-prs.json",
        &json!({"at": NOW, "rows": slugged(field(&input, "checks")?)?}),
    )?;
    let registry = meta.parent().ok_or("no root")?.join("repos.toml");

    fs::write(
        registry,
        "[repos.app]\nurl = \"git@github.com:Acme/App.git\"\n",
    )
    .map_err(|err| err.to_string())?;
    put(
        meta,
        "inbox/ws1.json",
        &json!({"events": [{"id": "a"}, {"id": "b", "readAtMs": 1}, {"id": "c"}]}),
    )?;
    for (id, record) in field(&input, "records")?.as_object().ok_or("records")? {
        put(meta, &format!("decorators/{id}.json"), record)?;
    }

    put_history(meta)
}

/// Oldest first: only the calls that started count, so the finished one and the torn line are left out.
fn put_history(meta: &Path) -> Res {
    let lines = [
        r#"{"kind":"claude","at":1,"event":"PreToolUse","tool":"Edit"}"#,
        r#"{"kind":"claude","at":2,"event":"PreToolUse","tool":"Bash","label":"cargo clippy"}"#,
        r#"{"kind":"claude","at":3,"event":"PostToolUse","tool":"Bash","label":"cargo clippy"}"#,
        r#"{"kind":"denial","at":4,"source":"guard","tool":"Bash","rule":"guard:x","reason":"x"}"#,
        r#"{"kind":"claude","at":4,"event":"PreToolUse","tool":"Bash","label":"git push"}"#,
        r#"{"kind":"claude","at":5,"event":"PreTo"#,
    ];
    let dir = meta.join("history");

    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    fs::write(dir.join("ws1.jsonl"), lines.join("\n")).map_err(|err| err.to_string())
}

#[test]
fn the_sidebar_is_built_from_the_state_agent_and_turn_files() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path().join(".overbridge");

    sidebar_world(&meta)?;

    let config = read_json(&fixture("gui-input").join("gui-sidebar.full.json"))?;
    let probe = Probe {
        now_ms: NOW,
        alive: &|_| false,
    };
    let settings = Settings {
        lists: held(&meta).lists,
        tops: held(&meta).tops,
        holds: serde_json::from_value(field(&config, "holds")?.clone())
            .map_err(|err| err.to_string())?,
        ..settings(&config)
    };
    let built = view_with(&meta, "sidebar", (probe, BOTS), &settings, &|_| {
        Facts::default()
    });
    let mut view = plain(built.map_err(|err| err.to_string())?);
    let mut want = read_json(&fixture("gui").join("gui-sidebar.full.json"))?;
    let version = |model: &mut Value| model.as_object_mut()?.remove("serverVersion");

    assert_eq!(version(&mut view), Some(json!(env!("CARGO_PKG_VERSION"))));
    version(&mut want);
    assert_eq!(view, plain(want));
    Ok(())
}

#[test]
fn a_stale_context_reading_and_a_malformed_top_file_are_left_off_the_row() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();

    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"repos": {}}}}),
    )?;
    put(meta, "top/ws1.json", &json!(["not", "a", "top"]))?;
    put(
        meta,
        "context/ws1.json",
        &json!({"at": NOW - 11 * 60 * 1000, "pct": 62}),
    )?;

    let view = get(meta, "sidebar").map_err(|err| err.to_string())?;
    let row = field(&view, "workspaces")?.get(0).ok_or("no row")?;

    assert_eq!(field(row, "ws")?, "ws1");
    assert_eq!(row.get("title"), None);
    assert_eq!(row.get("context"), None);
    Ok(())
}

#[test]
fn a_card_headlines_what_waits_on_you_and_chips_the_rest() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();

    put(
        meta,
        "state.json",
        &json!({
            "version": 1,
            "workspaces": {"ws1": {"repos": {}}},
            "watching": {"o/r#7": {"repo": "r", "slug": "o/r", "branch": "b", "pr": 7, "ws": "ws1"}}
        }),
    )?;
    put(
        meta,
        "agent/ws1.json",
        &json!({"state": "waiting", "tool": "ExitPlanMode", "at": NOW}),
    )?;
    put(
        meta,
        "check-queue/9.json",
        &json!({
            "pid": 9, "ws": "other", "command": "cargo test", "queuedAtMs": 1, "runningSinceMs": 2
        }),
    )?;
    put(
        meta,
        "check-queue/10.json",
        &json!({
            "pid": 10, "ws": "ws1", "command": "cargo clippy", "queuedAtMs": 3
        }),
    )?;

    // its owner is gone, so it is neither listed nor counted as ahead
    put(
        meta,
        "check-queue/11.json",
        &json!({"pid": 11, "ws": "ws1", "command": "cargo doc", "queuedAtMs": 0}),
    )?;

    let probe = Probe {
        now_ms: NOW,
        alive: &|pid| pid == 9 || pid == 10,
    };
    let card = field(
        &view(meta, "sidebar", probe, BOTS).map_err(|err| err.to_string())?,
        "workspaces",
    )?
    .get(0)
    .and_then(|row| row.get("state"))
    .cloned()
    .ok_or("no card")?;
    let texts: Vec<&str> = field(&card, "chips")?
        .as_array()
        .ok_or("chips")?
        .iter()
        .filter_map(|chip| chip.get("text")?.as_str())
        .collect();

    assert_eq!(field(field(&card, "headline")?, "key")?, "pending.plan");
    assert_eq!(texts, ["check queued · 2nd", "watching"]);
    assert_eq!(
        field(&card, "check")?,
        &json!({"kind": "lint", "running": false})
    );
    assert_eq!(
        field(&card, "pending")?[0],
        json!({"kind": "plan-approval", "count": 1, "since": NOW})
    );
    Ok(())
}

#[test]
fn a_row_counts_its_problems_and_shows_its_longest_running_check() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();

    put(
        meta,
        "state.json",
        &json!({
            "version": 1,
            "workspaces": {"ws1": {"admin": {}, "repos": {"app": {"branch": "b", "pr": 7}}}}
        }),
    )?;
    for (pid, command, since) in [(1, "cargo build", 9), (2, "vitest run a.ts", 5)] {
        put(
            meta,
            &format!("check-queue/{pid}.json"),
            &json!({
                "pid": pid, "ws": "ws1", "command": command, "queuedAtMs": pid, "runningSinceMs": since
            }),
        )?;
    }
    put(
        meta,
        "top/ws1.json",
        &json!({"at": NOW, "links": [{
            "label": "#7", "url": "u", "status": "failing",
            "pr": {
                "repo": "app", "number": 7, "title": "t", "draft": false, "stack": [], "humanThreads": 2,
                "checks": {"passed": 0, "pending": 0, "failing": ["lint"]}
            }
        }]}),
    )?;
    put(
        meta,
        "prlist-prs.json",
        &json!({"rows": [{"repo": "app", "number": 7, "botThreads": 3}]}),
    )?;

    let probe = Probe {
        now_ms: NOW,
        alive: &|_| true,
    };
    let sidebar = view_with(meta, "sidebar", (probe, BOTS), &held(meta), &|_| {
        Facts::default()
    })
    .map_err(|err| err.to_string())?;
    let row = field(&sidebar, "workspaces")?.get(0).ok_or("no row")?;
    let card = field(row, "state")?;

    assert_eq!(field(row, "admin")?, true);
    assert_eq!(field(card, "problems")?, 6);
    assert_eq!(
        field(card, "check")?,
        &json!({"kind": "test", "running": true})
    );
    Ok(())
}

#[test]
fn a_workspace_frozen_on_a_check_names_the_queued_program() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();

    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"repos": {}, "iceboxed": {"reason": "check-wait"}}}}),
    )?;
    put(
        meta,
        "check-queue/1.json",
        &json!({"pid": 1, "ws": "ws1", "command": "cargo test", "queuedAtMs": 1}),
    )?;
    let probe = Probe {
        now_ms: NOW,
        alive: &|_| true,
    };
    let shown = view(meta, "sidebar", probe, BOTS).map_err(|err| err.to_string())?;

    assert_eq!(
        shown["workspaces"][0]["hold"],
        json!({"reason": "check-wait", "standing": "paused", "checks": ["cargo"]})
    );
    Ok(())
}

#[test]
fn a_state_section_in_the_root_config_redraws_a_card_row() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let config = json!({ "state": { "rows": [{ "key": "pending.plan", "label": "plan waits", "color": "red" }] } });
    let probe = Probe {
        now_ms: NOW,
        alive: &|_| false,
    };

    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"repos": {}}}}),
    )?;
    put(
        meta,
        "agent/ws1.json",
        &json!({"state": "waiting", "tool": "ExitPlanMode", "at": NOW}),
    )?;

    let drawn = view_with(
        meta,
        "agent/ws1",
        (probe, BOTS),
        &settings(&config),
        &|_| Facts::default(),
    )
    .map_err(|err| err.to_string())?;
    let plain = view_with(
        meta,
        "agent/ws1",
        (probe, BOTS),
        &settings(&Value::Null),
        &|_| Facts::default(),
    )
    .map_err(|err| err.to_string())?;
    let headline = |view: &Value| -> Result<(String, String), String> {
        let line = field(field(view, "state")?, "headline")?;

        Ok((
            field(line, "text")?.to_string(),
            field(line, "color")?.to_string(),
        ))
    };

    assert_eq!(
        headline(&drawn)?,
        ("\"plan waits\"".to_owned(), "\"red\"".to_owned())
    );
    assert_ne!(headline(&plain)?.0, "\"plan waits\"");
    Ok(())
}

#[test]
fn a_pr_with_checks_still_running_waits_on_them_instead_of_heading_its_failure() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();

    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"repos": {}}}}),
    )?;
    put(meta, "agent/ws1.json", &json!({"state": "idle", "at": NOW}))?;

    for (status, pending, want) in [
        ("conflict", true, "run.ci"),
        ("failing", true, "run.ci"),
        ("conflict", false, "failure.conflict"),
        ("failing", false, "failure.ci"),
    ] {
        put(
            meta,
            "top/ws1.json",
            &json!({"at": NOW, "links": [{
                "label": "r#7",
                "url": "https://github.com/o/r/pull/7",
                "pr": {"repo": "r", "number": 7, "title": "t", "draft": false, "stack": [], "checksPending": pending},
                "status": status
            }]}),
        )?;

        let shown = get(meta, "sidebar").map_err(|err| err.to_string())?;

        assert_eq!(
            shown["workspaces"][0]["state"]["headline"]["key"], want,
            "{status}, pending {pending}"
        );
    }

    Ok(())
}

#[test]
fn the_orchestrator_view_carries_its_context_and_a_workspace_view_does_not() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();

    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"repos": {}}}}),
    )?;
    for ws in ["@root", "ws1"] {
        put(
            meta,
            &format!("context/{ws}.json"),
            &json!({"at": NOW, "pct": 31}),
        )?;
    }

    let root = get(meta, "agent/@root").map_err(|err| err.to_string())?;
    let workspace = get(meta, "agent/ws1").map_err(|err| err.to_string())?;

    assert_eq!(
        (&root["context"]["pct"], workspace.get("context")),
        (&json!(31), None)
    );
    Ok(())
}

#[test]
fn turns_come_from_the_ring_file() -> Res {
    let dir = temp_dir()?;
    let input = read_json(&fixture("gui-input").join("gui-turns.full.json"))?;

    put(
        dir.path(),
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"repos": {}}}}),
    )?;
    put(dir.path(), "turn/ws1.ring.json", field(&input, "ring")?)?;
    put(dir.path(), "context/ws1.json", field(&input, "context")?)?;

    let now_ms = field(&input, "now")?.as_u64().ok_or("now")?;
    let read = || {
        view(
            dir.path(),
            "turns/ws1",
            Probe {
                now_ms,
                alive: &|_| false,
            },
            BOTS,
        )
        .map_err(|err| err.to_string())
    };

    assert_eq!(read()?["turns"][0]["tools"], json!([]), "no history file");

    let records = field(&input, "history")?.as_array().ok_or("history")?;
    let lines: Vec<String> = records.iter().map(Value::to_string).collect();
    let history = format!("not json\n{}\n", lines.join("\n"));

    fs::create_dir_all(dir.path().join("history")).map_err(|err| err.to_string())?;
    fs::write(dir.path().join("history/ws1.jsonl"), history).map_err(|err| err.to_string())?;

    assert_eq!(
        read()?,
        read_json(&fixture("gui").join("gui-turns.full.json"))?
    );
    Ok(())
}

#[test]
fn a_view_that_is_not_there_is_a_named_error() -> Res {
    let dir = temp_dir()?;

    put(
        dir.path(),
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"repos": {}}}}),
    )?;

    let words: Vec<String> = [
        "turns/nope",
        "turns/../x",
        "turns",
        "sidebar/x",
        "top",
        "turns/ws1/x",
    ]
    .iter()
    .map(|path| get(dir.path(), path).map_or_else(|err| err.to_string(), |_| "ok".to_owned()))
    .collect();

    assert_eq!(
        words,
        [
            "no workspace nope",
            "no view turns/../x",
            "no view turns",
            "no view sidebar/x",
            "no view top",
            "no view turns/ws1/x"
        ]
    );
    Ok(())
}

#[test]
fn every_registered_repo_is_listed_and_only_a_fresh_read_passes() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path().join("meta");
    fs::create_dir_all(&meta).map_err(|err| err.to_string())?;
    fs::write(
        dir.path().join("repos.toml"),
        "[repos.app]\nurl = \"git@github.com:acme/app.git\"\n\
         [repos.local]\nurl = \"/srv/git/local.git\"\n\
         [repos.new]\nurl = \"git@github.com:acme/new.git\"\n",
    )
    .map_err(|err| err.to_string())?;
    let states = || -> Result<Vec<(Value, Value)>, String> {
        let view = get(&meta, "repos").map_err(|err| err.to_string())?;
        let rows = field(&view, "repos")?
            .as_array()
            .cloned()
            .unwrap_or_default();

        Ok(rows
            .iter()
            .map(|row| (row["repo"].clone(), row["state"].clone()))
            .collect())
    };
    let listed = |app: &str, new: &str| {
        vec![
            (json!("app"), json!(app)),
            (json!("local"), json!("noGithub")),
            (json!("new"), json!(new)),
        ]
    };

    assert_eq!(states()?, listed("notRead", "notRead"));

    let read = |at: u64, bare: &[&str]| json!({ "at": at, "others": [{ "repo": "app", "state": "passing" }], "bare": bare });
    put(&meta, "main-ci.json", &read(u64::MAX, &[]))?;
    assert_eq!(states()?, listed("passing", "notRead"));

    put(&meta, "main-ci.json", &read(u64::MAX, &["new"]))?;
    assert_eq!(states()?, listed("passing", "noCi"));

    put(&meta, "main-ci.json", &read(0, &["new"]))?;
    assert_eq!(states()?, listed("notRead", "notRead"));
    Ok(())
}

#[test]
fn a_repo_names_the_workspace_that_fixes_its_main() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path().join("meta");
    fs::create_dir_all(&meta).map_err(|err| err.to_string())?;
    fs::write(
        dir.path().join("repos.toml"),
        "[repos.app]\nurl = \"git@github.com:acme/app.git\"\n\
         [repos.web]\nurl = \"git@github.com:acme/web.git\"\n",
    )
    .map_err(|err| err.to_string())?;
    put(
        &meta,
        "state.json",
        &json!({ "version": 1, "workspaces": {
            "fix-main-app-2": { "topic": "task:app:fix-main-app" },
            "other": { "topic": "task:web:tidy" },
        } }),
    )?;

    let view = get(&meta, "repos").map_err(|err| err.to_string())?;
    let fixes: Vec<Value> = field(&view, "repos")?
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| row["fix"].clone())
        .collect();

    assert_eq!(fixes, [json!("fix-main-app-2"), Value::Null]);
    Ok(())
}

#[test]
fn armadas_are_read_by_name_past_a_broken_file_and_tag_their_workspaces() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let armada = |name: &str, ws: &str| {
        json!({ "name": name, "items": [
            { "repo": "app", "id": "7", "title": "Add it", "status": "running", "workspace": ws }
        ] })
    };

    assert_eq!(
        get(meta, "armadas").map_err(|err| err.to_string())?,
        json!({ "armadas": [] })
    );
    put(
        meta,
        "state.json",
        &json!({ "version": 1, "workspaces": { "w1": {}, "w2": {} } }),
    )?;
    put(meta, "armada/night.json", &armada("night", "w1"))?;
    put(meta, "armada/day.json", &armada("day", "w9"))?;
    put(meta, "armada/night-2.json", &armada("night-2", "w8"))?;
    put(
        meta,
        "armada/misshapen.json",
        &json!({ "name": "misshapen", "items": 3 }),
    )?;
    fs::write(meta.join("armada/torn.json"), "{").map_err(|err| err.to_string())?;

    let view = get(meta, "armadas").map_err(|err| err.to_string())?;
    let names: Vec<&Value> = field(&view, "armadas")?
        .as_array()
        .ok_or("not a list")?
        .iter()
        .filter_map(|armada| armada.get("name"))
        .collect();

    assert_eq!(names, ["day", "night", "night-2"]);
    let unreadable: Vec<Option<&Value>> = field(&view, "unreadable")?
        .as_array()
        .ok_or("not a list")?
        .iter()
        .map(|armada| armada.get("name"))
        .collect();
    assert_eq!(
        unreadable,
        [Some(&json!("misshapen")), Some(&json!("torn"))]
    );

    let sidebar = get(meta, "sidebar").map_err(|err| err.to_string())?;
    let members: Vec<Option<&Value>> = field(&sidebar, "workspaces")?
        .as_array()
        .ok_or("not a list")?
        .iter()
        .map(|row| row.get("armada"))
        .collect();

    assert_eq!(
        members,
        [Some(&json!({ "name": "night", "item": "app#7" })), None]
    );
    Ok(())
}

#[test]
fn a_missing_state_file_is_no_workspaces() -> Res {
    let dir = temp_dir()?;

    assert_eq!(
        get(dir.path(), "sidebar").map_err(|err| err.to_string())?,
        json!({"workspaces": [], "serverVersion": env!("CARGO_PKG_VERSION")})
    );
    Ok(())
}

#[test]
fn an_agent_file_is_dropped_when_stale_and_a_malformed_field_is_read_past() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();

    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"a": {"repos": {}}, "b": {"repos": {}}, "c": {"repos": {}}}}),
    )?;
    put(
        meta,
        "agent/a.json",
        &json!({"state": "busy", "at": NOW - 700_000}),
    )?;
    put(
        meta,
        "agent/b.json",
        &json!({"state": "busy", "at": NOW - 1, "goal": "fix 12", "action": "Read", "actionSince": NOW - 2_000_000}),
    )?;
    put(
        meta,
        "agent/c.json",
        &json!({"state": "waiting", "at": NOW - 1, "tool": "Bash", "goal": "fixing"}),
    )?;

    let got = get(meta, "sidebar").map_err(|err| err.to_string())?;
    let agents: Vec<(Value, Value, Value, Value)> = got["workspaces"]
        .as_array()
        .ok_or("workspaces")?
        .iter()
        .map(|row| {
            (
                row["agent"]["state"].clone(),
                row["agent"]["goal"].clone(),
                row["agent"]["action"].clone(),
                row["agent"]["tool"].clone(),
            )
        })
        .collect();

    assert_eq!(
        agents,
        [
            (json!("empty"), Value::Null, Value::Null, Value::Null),
            (json!("busy"), Value::Null, Value::Null, Value::Null),
            (
                json!("waiting"),
                json!("fixing"),
                Value::Null,
                json!("Bash")
            ),
        ]
    );
    Ok(())
}

#[test]
fn a_done_agent_reads_busy_while_its_subagents_run() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let now = u64::try_from(
        std::time::UNIX_EPOCH
            .elapsed()
            .map_err(|err| err.to_string())?
            .as_millis(),
    )
    .map_err(|err| err.to_string())?;

    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"a": {"repos": {}}}}),
    )?;
    put(meta, "agent/a.json", &json!({"state": "done", "at": now}))?;
    put(meta, "agent/a.sub/one", &json!({}))?;

    let got = view(
        meta,
        "sidebar",
        Probe {
            now_ms: now,
            alive: &|_| false,
        },
        BOTS,
    )
    .map_err(|err| err.to_string())?;
    let row = &got["workspaces"][0];

    assert_eq!(
        (&row["agent"]["state"], &row["group"]),
        (&json!("busy"), &json!("burning-tokens"))
    );
    Ok(())
}

#[test]
fn a_requested_script_is_read_from_disk_up_to_its_cap() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path().join(".overbridge");
    let script = dir.path().join("deploy");
    let body = format!("#!/bin/sh\ncp x /etc/x\n{}", "#\n".repeat(40_000));
    fs::write(&script, body).map_err(|err| err.to_string())?;
    let limits = Limits {
        max_pending: 10,
        expiry_ms: 60_000,
        max_per_hour: 100,
    };
    let new = NewRequest {
        argv: vec![script.display().to_string()],
        cwd: "/w/ws1/app".to_owned(),
        ws: "ws1".to_owned(),
        session: None,
        turn: None,
        why: String::new(),
        tainted: false,
        taint: Vec::new(),
        timeout_ms: 1000,
        manual: false,
        kind: None,
    };
    Store::new(&meta)
        .create(&new, &"a".repeat(32), &limits, NOW)
        .map_err(|err| err.to_string())?;

    let view = get(&meta, "requests").map_err(|err| err.to_string())?;

    let shown = view.pointer("/rows/0/shown/script").ok_or("no script")?;
    assert_eq!(
        shown.pointer("/lines/1"),
        Some(&json!({"text": "cp x /etc/x", "outside": true}))
    );
    assert!(
        field(shown, "warning")?
            .as_str()
            .is_some_and(|text| text.ends_with("Only its start is shown."))
    );

    Ok(())
}

#[test]
fn a_handed_command_stays_listed_with_its_output_while_it_runs() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let limits = Limits {
        max_pending: 10,
        expiry_ms: 60_000,
        max_per_hour: 100,
    };
    let new = NewRequest {
        argv: vec!["vault".to_owned(), "login".to_owned()],
        cwd: "/w/ws1/app".to_owned(),
        ws: "ws1".to_owned(),
        session: None,
        turn: None,
        why: "needs it".to_owned(),
        tainted: false,
        taint: Vec::new(),
        timeout_ms: 600_000,
        manual: false,
        kind: None,
    };
    let now = 1_759_999_990_000_u64;
    let id = "a".repeat(32);
    Store::new(meta)
        .create(&new, &id, &limits, now)
        .map_err(|err| err.to_string())?;
    let file = meta.join("requests").join(format!("{id}.json"));
    let mut running = read_json(&file)?;
    running["whyYou"] = json!("a browser");
    running["status"] = json!("running");
    running["startedAt"] = json!(now);
    running["output"] = json!("open https://id.example/go\n");
    put(meta, &format!("requests/{id}.json"), &running)?;

    let view = get(meta, "requests").map_err(|err| err.to_string())?;

    assert_eq!(view.pointer("/rows/0/status"), Some(&json!("running")));
    assert_eq!(
        view.pointer("/rows/0/shown/handed"),
        Some(&json!({
            "whyYou": r#"agent, unverified: "a browser""#,
            "output": ["open https://id.example/go"],
            "link": "https://id.example/go",
        }))
    );

    Ok(())
}

#[test]
fn requests_list_what_waits_oldest_first_and_leave_the_rest() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let store = Store::new(meta);
    let limits = Limits {
        max_pending: 10,
        expiry_ms: 60_000,
        max_per_hour: 100,
    };
    let new = |argv: &[&str], manual: bool| NewRequest {
        argv: argv.iter().map(|word| (*word).to_owned()).collect(),
        cwd: "/w/ws1/app".to_owned(),
        ws: "ws1".to_owned(),
        session: None,
        turn: None,
        why: "needs it".to_owned(),
        tainted: false,
        taint: Vec::new(),
        timeout_ms: 1000,
        manual,
        kind: None,
    };
    let now = 1_759_999_990_000;
    let newer = store
        .create(&new(&["ls"], false), &"b".repeat(32), &limits, now + 1)
        .map_err(|err| err.to_string())?;
    let older = store
        .create(&new(&["sudo", "ls"], true), &"a".repeat(32), &limits, now)
        .map_err(|err| err.to_string())?;
    let expired = store
        .create(
            &new(&["pwd"], false),
            &"c".repeat(32),
            &limits,
            now - 120_000,
        )
        .map_err(|err| err.to_string())?;

    let got = get(meta, "requests").map_err(|err| err.to_string())?;
    let rows = got["rows"].as_array().ok_or("rows")?;
    let seen: Vec<(&str, &str, &str, Option<u64>)> = rows
        .iter()
        .map(|row| {
            (
                row["id"].as_str().unwrap_or_default(),
                row["status"].as_str().unwrap_or_default(),
                row["digest"].as_str().unwrap_or_default(),
                row["timeoutMs"].as_u64(),
            )
        })
        .collect();

    assert_eq!(
        seen,
        [
            (
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "manual",
                older.digest.as_str(),
                Some(1000)
            ),
            (
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "pending",
                newer.digest.as_str(),
                Some(1000)
            ),
        ]
    );
    assert_eq!(expired.id, "c".repeat(32));

    let file = meta
        .join("requests")
        .join(format!("{}.json", "b".repeat(32)));
    let mut stated = read_json(&file)?;
    stated["reaches"] = json!("staging only");
    put(meta, &format!("requests/{}.json", "b".repeat(32)), &stated)?;
    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"tasks": [
            {"id": 1, "title": "one", "kind": "impl", "created": "2026-01-01T00:00:00.000Z"}
        ]}}}),
    )?;

    let got = get(meta, "requests").map_err(|err| err.to_string())?;

    assert_eq!(
        [
            &got["rows"][1]["shown"]["reaches"],
            &got["rows"][1]["shown"]["undo"],
            &got["rows"][1]["shown"]["waiting"],
        ],
        [
            &json!("agent, unverified: \"staging only\""),
            &json!("not stated"),
            &json!(
                "nothing runs until you decide. The agent may wait or work on. 1 task open in this workspace"
            ),
        ]
    );
    Ok(())
}

#[test]
fn decisions_are_read_from_the_history_of_the_workspaces_in_state() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let decided = |program: &str| json!({"kind": "request", "at": 5, "event": "denied", "program": program, "tainted": false});
    let other = json!({"kind": "tool", "at": 6, "label": "\"request\""});

    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"repos": {}}}}),
    )?;
    fs::create_dir_all(meta.join("history")).map_err(|err| err.to_string())?;
    fs::write(
        meta.join("history/ws1.jsonl"),
        format!("not json\n{other}\n{}\n", decided("curl")),
    )
    .map_err(|err| err.to_string())?;
    fs::write(
        meta.join("history/gone.jsonl"),
        format!("{}\n", decided("rm")),
    )
    .map_err(|err| err.to_string())?;

    assert_eq!(
        get(meta, "requests").map_err(|err| err.to_string())?,
        json!({"rows": [], "decided": [{"ws": "ws1", "program": "curl", "outcome": "denied", "at": 5}]})
    );
    fs::write(meta.join("state.json"), "not json").map_err(|err| err.to_string())?;
    assert_eq!(
        get(meta, "requests").map_err(|err| err.to_string()),
        Err("state.json: expected ident at line 1 column 2".to_owned())
    );
    Ok(())
}

#[test]
fn proposals_list_the_open_ones_of_every_batch_and_skip_what_does_not_read() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let app = meta.join("app");
    fs::create_dir_all(&app).map_err(|err| err.to_string())?;
    let here = app.display().to_string();
    let moved = |name: &str| -> Result<Value, String> {
        let text = read_json(&fixture(name).join("gui-proposals.full.json"))?.to_string();
        serde_json::from_str(&text.replace("/w/ws1/app", &here)).map_err(|err| err.to_string())
    };
    let input = moved("gui-input")?;
    let readme = &field(&input, "files")?[format!("{here}/README.md")]["text"];
    fs::write(app.join("README.md"), readme.as_str().unwrap_or_default())
        .map_err(|err| err.to_string())?;
    fs::write(app.join("CLAUDE.md"), [0xff_u8]).map_err(|err| err.to_string())?;

    put(
        meta,
        "propose/ws1.json",
        &json!({"v": 1, "nextId": 4, "proposals": field(&input, "batches")?["ws1"]}),
    )?;
    put(meta, "propose/ws2.json", &json!({"v": 2, "proposals": []}))?;
    fs::write(meta.join("propose").join("ws3.json"), "not json").map_err(|err| err.to_string())?;

    assert_eq!(
        get(meta, "proposals").map_err(|err| err.to_string())?,
        moved("gui")?
    );
    assert_eq!(
        get(&meta.join("none"), "proposals").map_err(|err| err.to_string())?,
        json!({"rows": []})
    );
    Ok(())
}

#[test]
fn a_proposed_file_outside_its_folder_is_not_read() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let app = meta.join("app");
    fs::create_dir_all(&app).map_err(|err| err.to_string())?;
    fs::write(meta.join("outside.md"), "a\n").map_err(|err| err.to_string())?;
    put(
        meta,
        "propose/ws1.json",
        &json!({"v": 1, "proposals": [{"id": 1, "rev": 1, "dir": app, "file": "../outside.md",
            "kind": "docs", "why": "w", "diff": "@@ -1 +1 @@\n-a\n+b\n", "status": "pending"}]}),
    )?;

    let model = get(meta, "proposals").map_err(|err| err.to_string())?;

    assert_eq!(
        (&model["rows"][0]["unshown"], &model["rows"][0]["whole"]),
        (
            &json!("the file is outside the proposal's folder"),
            &Value::Null
        )
    );
    Ok(())
}

#[test]
fn the_cache_views_are_built_from_the_files_the_panes_read() -> Res {
    let model = |name: &str| read_json(&fixture("gui").join(name));
    let input = |name: &str| read_json(&fixture("gui-input").join(name));
    let dir = temp_dir()?;
    let meta = dir.path();

    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"repos": {}}}}),
    )?;
    put(
        meta,
        "top/ws1.json",
        field(&input("gui-top.full.json")?, "cache")?,
    )?;
    put(
        meta,
        "worklist.json",
        field(&input("gui-worklist.full.json")?, "cache")?,
    )?;
    put(meta, "prlist-prs.json", &input("gui-prs.full.json")?)?;

    assert_eq!(
        plain(get(meta, "top/ws1").map_err(|err| err.to_string())?),
        model("gui-top.full.json")?
    );
    assert_eq!(
        get(meta, "worklist").map_err(|err| err.to_string())?,
        model("gui-worklist.full.json")?
    );
    assert_eq!(
        get(meta, "prs/prs").map_err(|err| err.to_string())?,
        model("gui-prs.full.json")?
    );
    Ok(())
}

#[test]
fn a_cache_that_does_not_read_is_an_empty_view_and_a_bad_row_is_dropped() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let row = json!({"repo": "a/b", "id": "1", "title": "t", "url": "u", "status": "todo", "labels": [], "blockedBy": [], "updatedAt": "x"});

    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"repos": {}}}}),
    )?;
    put(meta, "top/ws1.json", &json!({"at": "x"}))?;
    put(
        meta,
        "worklist.json",
        &json!({"at": 7, "rows": [row, {"id": 3}], "notes": ["n", 4]}),
    )?;
    let mut ranked = row;
    ranked.as_object_mut().ok_or("row")?.extend([
        ("rank".to_owned(), json!(1)),
        ("ready".to_owned(), json!(true)),
        ("stream".to_owned(), json!(1)),
        ("reasons".to_owned(), json!(["ready"])),
        ("silenced".to_owned(), json!(false)),
    ]);

    assert_eq!(
        (
            plain(get(meta, "top/ws1").map_err(|err| err.to_string())?),
            get(meta, "worklist").map_err(|err| err.to_string())?,
            get(meta, "prs/reviews").map_err(|err| err.to_string())?,
            get(meta, "prs/other").map_err(|err| err.to_string()),
        ),
        (
            json!({"ws": "ws1", "at": 0, "links": [], "buttons": []}),
            json!({"at": 7, "rows": [ranked], "notes": ["n"]}),
            json!({"kind": "reviews", "at": 0, "rows": [], "reviewEnv": false}),
            Err("no view prs/other".to_owned()),
        )
    );
    Ok(())
}

#[test]
fn an_agent_view_carries_the_workspace_browser_that_is_alive() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path().join("meta");
    let record = |pid: u32| json!({"pid": pid, "startedAtMs": 7});

    put(
        &meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"w1": {"repos": {}}}}),
    )?;
    put(
        dir.path(),
        "w1/.overbridge/apps/b-repo/@browser.json",
        &record(300),
    )?;
    put(
        dir.path(),
        "w1/.overbridge/apps/a-repo/@browser.json",
        &record(200),
    )?;

    let ask = |live: u32| {
        view(
            &meta,
            "agent/w1",
            Probe {
                now_ms: NOW,
                alive: &move |pid| pid == live,
            },
            BOTS,
        )
        .map(|model| model.get("browser").cloned())
        .map_err(|err| err.to_string())
    };

    assert_eq!(
        ask(300)?,
        Some(json!({"repo": "b-repo", "pid": 300, "startedAtMs": 7}))
    );
    assert_eq!(
        ask(200)?,
        Some(json!({"repo": "a-repo", "pid": 200, "startedAtMs": 7}))
    );
    assert_eq!(ask(1)?, None);
    Ok(())
}

#[test]
fn a_task_list_that_is_not_a_list_leaves_the_sidebar_readable() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"w": {"repos": {}, "tasks": null}}}),
    )?;

    let got = get(meta, "sidebar").map_err(|err| err.to_string())?;

    assert_eq!(got["workspaces"][0]["ws"], json!("w"));
    Ok(())
}

#[test]
fn the_tasks_view_drops_a_row_it_cannot_read() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"w": {"repos": {}, "tasks": [
            {"id": 1},
            {"id": 2, "title": "Commit it", "kind": "commit", "created": "t"}
        ]}}}),
    )?;

    let got = get(meta, "tasks/w").map_err(|err| err.to_string())?;

    assert_eq!(
        got["left"],
        json!([{"id": 2, "title": "Commit it", "kind": "commit", "started": false, "failed": false, "waitingOn": []}])
    );
    Ok(())
}

#[test]
fn a_review_workspace_reads_its_held_findings_and_the_listed_base() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let input = read_json(&fixture("gui-input").join("gui-held.full.json"))?;
    let listed = field(&input, "listed")?;

    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {
            "app-review-7": {"repos": {}, "review": field(&input, "env")?},
            "plain": {"repos": {}}
        }}),
    )?;
    put(
        meta,
        "review-held/app-review-7.json",
        field(&input, "held")?,
    )?;
    put(
        meta,
        "review-asks/app-review-7.json",
        &json!({"asks": field(&input, "asks")?}),
    )?;
    put(
        meta,
        "review-drafts/app-review-7.json",
        field(&input, "drafts")?,
    )?;
    put(
        meta,
        "prlist-reviews.json",
        &json!({"at": field(listed, "at")?, "rows": [
            {"repo": "Acme/App", "number": 7, "head": field(listed, "head")?, "base": field(listed, "base")?}
        ]}),
    )?;

    let got = get(meta, "held/app-review-7").map_err(|err| err.to_string())?;

    assert_eq!(got, read_json(&fixture("gui").join("gui-held.full.json"))?);
    let base = |ws| {
        let reviews = stored(meta, "prlist-reviews.json");

        ob_view::read::review_base(meta, ws, reviews.as_deref()).map_err(|err| err.to_string())
    };
    assert_eq!(base("app-review-7")?, Some("feat/a".to_owned()));
    assert_eq!(base("plain")?, None);

    let mut env = field(&input, "env")?.clone();
    env["base"] = json!("feat/stored");
    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {
            "app-review-7": {"repos": {}, "review": env},
            "plain": {"repos": {}}
        }}),
    )?;
    put(meta, "prlist-reviews.json", &json!({"at": 1, "rows": []}))?;
    assert_eq!(base("app-review-7")?, Some("feat/stored".to_owned()));
    assert_eq!(
        get(meta, "held/app-review-7").map_err(|err| err.to_string())?["base"],
        json!("feat/stored")
    );

    put(
        meta,
        "prlist-reviews.json",
        &json!({"at": field(listed, "at")?, "error": "rate limited", "rows": [
            {"repo": "acme/app", "number": 7, "head": "newer"}
        ]}),
    )?;
    let stale = get(meta, "held/app-review-7").map_err(|err| err.to_string())?;
    assert_eq!(stale.get("newCommits"), None);
    assert!(matches!(
        get(meta, "held/plain"),
        Err(ViewError::NoWorkspace(_))
    ));
    Ok(())
}

#[test]
fn a_review_row_joins_its_environment_and_silence_from_the_meta_files() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let row = |number: u64| json!({"repo": "a/b", "number": number, "title": "t", "url": format!("u{number}"), "author": "x", "draft": false, "updatedAt": "x", "group": "direct"});
    let env = |pr: u64| json!({"repos": {}, "review": {"slug": "a/b", "pr": pr, "head": "h", "status": "ready", "since": "x"}});

    put(
        meta,
        "prlist-reviews.json",
        &json!({"at": 1, "rows": [row(1), row(2)]}),
    )?;
    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"r1": env(1), "r2": env(2)}}),
    )?;
    put(
        meta,
        "review-held/r1.json",
        &json!({"head": "i", "at": "y", "findings": [{"severity": "nit", "keep": true}]}),
    )?;
    put(meta, "review-held/r2.json", &json!({"findings": "broken"}))?;
    put(
        meta,
        "silenced.json",
        &json!({"items": {"u2": {"state": "silenced", "at": "2026-01-01T00:00:00Z"}}}),
    )?;

    let seen = get(meta, "prs/reviews").map_err(|err| err.to_string())?;
    let rows = field(&seen, "rows")?;

    assert_eq!(
        rows.pointer("/0/review"),
        Some(&json!({"ws": "r1", "status": "ready", "head": "i", "at": "y", "kept": 1, "held": 1}))
    );
    assert_eq!(
        rows.pointer("/1/review"),
        Some(&json!({"ws": "r2", "status": "ready", "head": "h", "kept": 0, "held": 0}))
    );
    assert_eq!(rows.pointer("/0/silenced"), None);
    assert_eq!(rows.pointer("/1/silenced"), Some(&json!(true)));
    Ok(())
}

#[test]
fn the_work_index_joins_the_cache_files_with_the_held_work_list() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    put(meta, "state.json", &json!({ "workspaces": {} }))?;
    put(
        meta,
        "worklist.json",
        &json!({ "at": NOW, "notes": [], "rows": [
            { "id": "ENG-20", "title": "Export", "url": "u", "status": "in-progress" },
        ] }),
    )?;

    let model = work_index(meta)?;

    assert_eq!(
        (&model["tickets"][0]["key"], &model["prs"]),
        (&json!("ENG-20"), &json!([]))
    );
    Ok(())
}

#[test]
fn the_work_index_keys_github_tickets_by_repo_and_links_parents_and_prs() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path().join(".overbridge");
    let meta = meta.as_path();
    fs::create_dir_all(meta).map_err(|err| err.to_string())?;
    register_app(dir.path(), "o/app")?;
    put(
        meta,
        "state.json",
        &json!({ "version": 1, "workspaces": {
            "ws1": { "repos": { "app": { "branch": "patch-1" } } },
        } }),
    )?;
    put(
        meta,
        "lineage.json",
        &json!({ "k": { "at": NOW, "nodes": [
            { "id": "7", "title": "Done", "url": "https://github.com/o/app/issues/7", "category": "done" },
        ] } }),
    )?;
    put(
        meta,
        "outcomes/old.json",
        &json!({ "end": { "at": 1, "item": "#7", "repos": ["app"] } }),
    )?;
    put(
        meta,
        "prlist-reviews.json",
        &json!({ "at": NOW, "rows": [
            { "repo": "o/app", "number": 3, "url": "https://github.com/o/app/pull/3", "branch": "patch-1" },
        ] }),
    )?;
    put(
        meta,
        "worklist.json",
        &json!({ "at": NOW, "notes": [], "rows": [{
            "id": "ENG-3", "title": "Export", "url": "u", "status": "in-progress",
            "epic": "ENG-2", "initiative": "ENG-1",
            "pr": { "number": 9, "url": "https://github.com/o/app/pull/9", "state": "open" },
        }, {
            "id": "ENG-2", "title": "Exports", "url": "e", "status": "in-progress",
        }] }),
    )?;

    let model = work_index(meta)?;
    let tickets: Vec<(Option<&str>, Option<&str>)> = field(&model, "tickets")?
        .as_array()
        .ok_or("tickets")?
        .iter()
        .map(|row| (row["key"].as_str(), row["parent"].as_str()))
        .collect();
    let prs: Vec<(Option<u64>, Option<&str>)> = field(&model, "prs")?
        .as_array()
        .ok_or("prs")?
        .iter()
        .map(|row| (row["number"].as_u64(), row["ticket"].as_str()))
        .collect();

    assert_eq!(
        (tickets, prs),
        (
            vec![
                (Some("app#7"), None),
                (Some("ENG-3"), Some("ENG-2")),
                (Some("ENG-1"), None),
                (Some("ENG-2"), Some("ENG-1")),
            ],
            vec![(Some(9), Some("ENG-3"))]
        )
    );
    Ok(())
}

#[test]
fn the_work_index_keeps_to_registered_repos_and_indexes_listed_links() -> Res {
    let dir = temp_dir()?;
    register_app(dir.path(), "acme/app")?;
    let meta = dir.path().join(".overbridge");
    let meta = meta.as_path();
    let url = |number: u64| format!("https://git.example/acme/app/pull/{number}");
    put(
        meta,
        "state.json",
        &json!({ "version": 1, "workspaces": { "live": { "repos": { "app": { "branch": "b", "pr": 7 } } } } }),
    )?;
    put(
        meta,
        "prlist-prs.json",
        &json!({ "at": NOW, "rows": [{ "repo": "other/app", "number": 7, "url": "https://git.example/other/app/pull/7" }] }),
    )?;
    put(
        meta,
        "worklist.json",
        &json!({ "at": NOW, "rows": [{
            "repo": "app", "id": "ENG-1", "title": "t", "url": "u", "status": "in-progress",
            "pr": { "url": url(1), "state": "unknown" },
            "links": [{ "kind": "pr", "id": "app#2", "url": url(2) }],
        }] }),
    )?;

    let model = work_index(meta)?;
    let prs: Vec<(Option<u64>, Option<&str>, Option<&str>)> = field(&model, "prs")?
        .as_array()
        .ok_or("prs")?
        .iter()
        .map(|row| {
            (
                row["number"].as_u64(),
                row["ticket"].as_str(),
                row["state"].as_str(),
            )
        })
        .collect();

    assert_eq!(
        prs,
        vec![
            (Some(1), Some("ENG-1"), None),
            (Some(2), Some("ENG-1"), None)
        ]
    );
    Ok(())
}

#[test]
fn the_work_index_trusts_only_state_it_can_date_and_name() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path().join(".overbridge");
    let meta = meta.as_path();
    let url = |number: u64| format!("https://git.example/o/app/pull/{number}");
    let listed = |number: u64| json!({ "repo": "o/app", "number": number, "url": url(number), "branch": "x" });
    let linked = |number: u64, status: Option<&str>, checks: Value| {
        json!({ "label": "PR", "url": url(number), "status": status, "pr": {
            "repo": "app", "number": number, "title": "t", "draft": false, "stack": [], "checks": checks,
        } })
    };
    put(
        meta,
        "state.json",
        &json!({ "version": 1, "workspaces": {
            "live": { "repos": { "app": { "branch": "b", "pr": 1 } } },
            "cold": { "repos": { "app": { "branch": "c", "pr": 5 } } },
        } }),
    )?;
    put(
        meta,
        "top/live.json",
        &json!({ "at": NOW, "links": [
            linked(1, Some("conflict"), json!({ "passed": 2, "pending": 0, "failing": [] })),
            linked(6, None, Value::Null),
            linked(7, None, Value::Null),
        ] }),
    )?;
    put(
        meta,
        "outcomes/cold.json",
        &json!({ "updatedAt": NOW, "layers": { "app@c": {
            "repo": "app", "branch": "c", "updatedAt": NOW,
            "pr": { "number": 5, "url": url(5), "state": "unknown" },
        } } }),
    )?;
    let mut merged = listed(6);
    merged["merged"] = json!(true);
    put(
        meta,
        "prlist-prs.json",
        &json!({ "at": NOW, "rows": [merged] }),
    )?;
    put(
        meta,
        "prlist-reviews.json",
        &json!({ "at": NOW, "error": "HTTP 502", "rows": [listed(7)] }),
    )?;
    put(
        meta,
        "worklist.json",
        &json!({ "at": NOW, "notes": [], "rows": [{
            "id": "ENG-3", "title": "Sub", "url": "u", "status": "in-progress",
            "parent": "ENG-2", "epic": "ENG-1",
        }] }),
    )?;

    let model = work_index(meta)?;
    let tickets: Vec<(Option<&str>, Option<&str>)> = field(&model, "tickets")?
        .as_array()
        .ok_or("tickets")?
        .iter()
        .map(|row| (row["key"].as_str(), row["parent"].as_str()))
        .collect();
    let mut prs: Vec<(Option<u64>, Option<&str>, Option<&str>)> = field(&model, "prs")?
        .as_array()
        .ok_or("prs")?
        .iter()
        .map(|row| {
            (
                row["number"].as_u64(),
                row["state"].as_str(),
                row["checks"].as_str(),
            )
        })
        .collect();
    prs.sort_unstable();

    assert_eq!(
        (tickets, prs),
        (
            vec![
                (Some("ENG-3"), Some("ENG-2")),
                (Some("ENG-2"), Some("ENG-1")),
                (Some("ENG-1"), None)
            ],
            vec![
                (Some(1), Some("open"), Some("passing")),
                (Some(5), None, None),
                (Some(6), Some("merged"), None),
                (Some(7), None, None),
            ]
        )
    );
    Ok(())
}

#[test]
fn a_worklist_nobody_holds_is_empty_whatever_is_on_disk() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    put(
        meta,
        "worklist.json",
        &json!({"at": 7, "rows": [], "notes": ["n"]}),
    )?;

    let model = view(
        meta,
        "worklist",
        Probe {
            now_ms: NOW,
            alive: &|_| false,
        },
        BOTS,
    )
    .map_err(|err| err.to_string())?;

    assert_eq!(
        (&model["at"], &model["rows"], &model["notes"]),
        (&json!(0), &json!([]), &json!([]))
    );
    Ok(())
}

#[test]
fn the_worklist_is_ranked_over_the_facts_the_reader_is_given() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let row = |id: &str| json!({"repo": "app", "id": id, "title": "t", "url": id, "status": "todo", "labels": [], "blockedBy": [], "updatedAt": "x"});
    let probe = Probe {
        now_ms: NOW,
        alive: &|_| false,
    };

    put(
        meta,
        "worklist.json",
        &json!({"at": 7, "rows": [row("1"), row("2")], "notes": []}),
    )?;

    let view = view_with(meta, "worklist", (probe, BOTS), &held(meta), &|rows| {
        Facts {
            silenced: rows.iter().skip(1).map(|row| row.url.clone()).collect(),
            ..Facts::default()
        }
    })
    .map_err(|err| err.to_string())?;
    let silenced: Vec<&Value> = field(&view, "rows")?
        .as_array()
        .ok_or("rows")?
        .iter()
        .map(|row| &row["silenced"])
        .collect();

    assert_eq!(silenced, [&json!(false), &json!(true)]);
    Ok(())
}

#[test]
fn the_worklist_counts_tickets_blocked_outside_the_cached_rows() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let row = json!({"repo": "app", "id": "1", "title": "t", "url": "u1", "status": "todo", "labels": [], "blockedBy": [], "updatedAt": "x"});
    let wait = |blocker: &str, blocked: &str| json!({"repo": "app", "blocker": blocker, "blocked": blocked});

    put(
        meta,
        "worklist.json",
        &json!({"at": 7, "rows": [row], "notes": [], "waits": [wait("u1", "u2"), wait("u2", "u3")]}),
    )?;

    let view = get(meta, "worklist").map_err(|err| err.to_string())?;

    assert_eq!(view["rows"][0]["frees"], json!({"direct": 1, "total": 2}));
    Ok(())
}

#[test]
fn a_class_stays_with_its_own_row_when_two_share_a_key_and_labels() -> Res {
    let dir = temp_dir()?;
    let meta = dir.path();
    let row = |repo: &str| json!({"repo": repo, "id": "AB-1", "title": "t", "url": repo, "status": "todo", "labels": [], "blockedBy": [], "updatedAt": "x"});
    let probe = Probe {
        now_ms: NOW,
        alive: &|_| false,
    };

    put(
        meta,
        "worklist.json",
        &json!({"at": 7, "rows": [row("web"), row("app")], "notes": []}),
    )?;

    let view = view_with(meta, "worklist", (probe, BOTS), &held(meta), &|_| Facts {
        classes: vec![
            Some(RowClass {
                name: "urgent".to_owned(),
                rank: 0,
            }),
            Some(RowClass {
                name: "later".to_owned(),
                rank: 1,
            }),
        ],
        ..Facts::default()
    })
    .map_err(|err| err.to_string())?;
    let first = &field(&view, "rows")?[0];

    assert_eq!(first["repo"], json!("web"));
    assert!(first["reasons"].to_string().contains("class urgent"));
    Ok(())
}

#[rstest::rstest]
#[case::agent_working("busy", Some(true))]
#[case::agent_idle("idle", None)]
fn a_pr_row_is_busy_while_its_workspace_is_not_idle(
    #[case] state: &str,
    #[case] want: Option<bool>,
) -> Res {
    let dir = temp_dir()?;
    let meta = dir.path().join(".overbridge");
    let meta = meta.as_path();
    fs::create_dir_all(meta).map_err(|err| err.to_string())?;
    register_app(dir.path(), "Acme/App")?;
    // #7 sits above #6 in one stack; the claim names only #7
    let bare = dir.path().join(".bare/app.git");
    fs::create_dir_all(&bare).map_err(|err| err.to_string())?;
    fs::write(
        bare.join("gh-stack"),
        r#"{"stacks":[{"trunk":{"branch":"main"},"branches":[{"branch":"a","pullRequest":{"number":6}},{"branch":"b","pullRequest":{"number":7}}]}]}"#,
    )
    .map_err(|err| err.to_string())?;
    put(
        meta,
        "state.json",
        &json!({"version": 1, "workspaces": {"ws1": {"repos": {"app": {"branch": "b", "pr": 7}}}}}),
    )?;
    put(
        meta,
        "agent/ws1.json",
        &json!({"state": state, "since": NOW}),
    )?;
    put(
        meta,
        "prlist-prs.json",
        &json!({"at": NOW, "rows": [{
            "repo": "Acme/App", "number": 6, "title": "t", "url": "u", "author": "me",
            "draft": false, "updatedAt": "2026-12-01T00:00:00Z", "decision": "CHANGES_REQUESTED",
        }]}),
    )?;

    let view = get(meta, "prs/prs").map_err(|err| err.to_string())?;
    let row = field(&view, "rows")?.get(0).ok_or("no row")?;

    assert_eq!(row.get("busy").and_then(Value::as_bool), want);
    Ok(())
}

#[test]
fn an_armada_summary_reads_the_last_closed_record_and_counts_tokens_since_the_ticket_began() -> Res
{
    let dir = temp_dir()?;
    let meta = dir.path();
    let closed = |closed_at: u64, title: &str| {
        json!({"name": "night", "mode": "pr", "created_at": 1000, "closed_at": closed_at,
            "items": [{"repo": "app", "id": "1", "title": title, "status": "merged",
                "workspace": "w1", "started_at": NOW - 1000, "landed_at": NOW}]})
    };
    put(
        meta,
        "armada/closed/night.2000.json",
        &closed(2000, "first run"),
    )?;
    put(
        meta,
        "armada/closed/night.3000.json",
        &closed(3000, "last run"),
    )?;
    let usage = |at: u64, input: u64| {
        json!({"kind": "usage", "ws": "w1", "at": at, "input": input, "output": 1,
            "cacheCreate": 2, "cacheRead": 3})
        .to_string()
    };
    fs::create_dir_all(meta.join("history")).map_err(|err| err.to_string())?;
    fs::write(
        meta.join("history/w1.jsonl"),
        format!(
            "{}\n{}\n{}\n",
            usage(NOW - 5000, 500),
            usage(NOW - 500, 10),
            usage(NOW + 500, 900)
        ),
    )
    .map_err(|err| err.to_string())?;

    let view = get(meta, "armadas/night").map_err(|err| err.to_string())?;

    assert_eq!(view["closedAt"], json!(3000));
    assert_eq!(view["rows"][0]["title"], json!("last run"));
    assert_eq!(view["rows"][0]["removed"], json!(true));
    assert_eq!(view["totals"]["tokens"], json!(16));
    assert!(matches!(
        get(meta, "armadas/other"),
        Err(ViewError::State(_))
    ));
    fs::write(meta.join("armada/night.json"), "{").map_err(|err| err.to_string())?;
    assert!(
        matches!(get(meta, "armadas/night"), Err(ViewError::State(why)) if why.contains("night.json"))
    );
    Ok(())
}

#[test]
fn a_card_names_the_kind_check_history_records() -> Res {
    for (ticket, kind) in [
        (json!({"command": "cargo doc"}), "docs"),
        (json!({"command": "cargo machete"}), "deps"),
        (json!({"command": "cargo check"}), "types"),
        (
            json!({"command": "just e2e-web", "kind": "visual"}),
            "visual",
        ),
    ] {
        let dir = temp_dir()?;
        let meta = dir.path();
        put(
            meta,
            "state.json",
            &json!({"version": 1, "workspaces": {"ws1": {"repos": {}}}}),
        )?;
        let mut queued = ticket;
        queued["pid"] = json!(1);
        queued["ws"] = json!("ws1");
        queued["queuedAtMs"] = json!(1);
        put(meta, "check-queue/1.json", &queued)?;
        let probe = Probe {
            now_ms: NOW,
            alive: &|_| true,
        };

        let sidebar = view(meta, "sidebar", probe, BOTS).map_err(|err| err.to_string())?;

        assert_eq!(
            sidebar["workspaces"][0]["state"]["check"]["kind"],
            json!(kind),
            "{queued}"
        );
    }
    Ok(())
}
