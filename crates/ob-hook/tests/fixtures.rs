//! Replays `proto/fixtures/hook/*.json` (edited by hand): the files left under `.overbridge` must
//! match byte for byte, with times and ids masked. Every other event must route to `Route::Exec`.

use rstest::rstest;
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ob_hook::dispatch::{Route, route};
use ob_hook::{Env, Ports, Timer, run};
use obd_client::{Client, NotifyOptions};
use pretty_assertions::assert_eq;
use serde_json::Value;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../proto/fixtures/hook");

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Masks uuids, runs of 12+ digits (times) and ISO times, as the fixtures were recorded.
fn normalize(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0;

    while let Some(&ch) = chars.get(index) {
        let rest: String = chars.iter().skip(index).take(36).collect();

        if is_uuid(&rest) {
            out.push_str("<uuid>");
            index = index.saturating_add(36);
        } else if ch.is_ascii_digit() {
            let run: usize = chars
                .iter()
                .skip(index)
                .take_while(|digit| digit.is_ascii_digit())
                .count();

            if run >= 12 {
                out.push_str("<ms>");
            } else {
                out.extend(chars.iter().skip(index).take(run));
            }

            index = index.saturating_add(run);
        } else {
            out.push(ch);
            index = index.saturating_add(1);
        }
    }

    out
}

/// `normalize`, and for the automation log the entry ids, which hold the writer's pid.
fn masked(name: &str, text: &str) -> String {
    let text = normalize(text);

    if !name.starts_with("automation/") {
        return text;
    }

    let mut parts = text.split(r#""id":"<ms>-"#);
    let first = parts.next().unwrap_or_default().to_owned();

    parts.fold(first, |out, part| {
        let rest = part.split_once('"').map_or("", |(_, rest)| rest);

        format!(r#"{out}"id":"<id>"{rest}"#)
    })
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(index, ch)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                ch == '-'
            } else {
                ch.is_ascii_digit() || ('a'..='f').contains(&ch)
            }
        })
}

fn snapshot(dir: &Path) -> Result<BTreeMap<String, String>, Box<dyn Error>> {
    fn walk(
        base: &Path,
        dir: &Path,
        out: &mut BTreeMap<String, String>,
    ) -> Result<(), Box<dyn Error>> {
        for entry in fs::read_dir(dir)?.flatten() {
            let path = entry.path();

            if path.is_dir() {
                walk(base, &path, out)?;
            } else {
                let name = path.strip_prefix(base)?.to_string_lossy().into_owned();
                let text = masked(&name, &fs::read_to_string(&path)?);

                out.insert(name, text);
            }
        }

        Ok(())
    }

    let mut out = BTreeMap::new();

    walk(dir, dir, &mut out)?;

    Ok(out)
}

fn fixtures() -> Result<Vec<(String, Value)>, Box<dyn Error>> {
    let mut files: Vec<PathBuf> = fs::read_dir(FIXTURES)?
        .flatten()
        .map(|entry| entry.path())
        .collect();

    files.sort();

    files
        .into_iter()
        .map(|part| {
            let name = part
                .file_stem()
                .ok_or_else(|| io::Error::other(format!("{} has no name", part.display())))?;

            Ok((
                name.to_string_lossy().into_owned(),
                serde_json::from_slice(&fs::read(&part)?)?,
            ))
        })
        .collect()
}

/// Record `input` in a fresh root as workspace `ws1` and return what was written and what was printed.
fn record(input: &Value) -> Result<(BTreeMap<String, String>, Value), Box<dyn Error>> {
    record_over(input, &[])
}

/// `record` over a metadata folder that already holds `seed`, as paths and contents.
fn record_over(
    input: &Value,
    seed: &[(&str, &str)],
) -> Result<(BTreeMap<String, String>, Value), Box<dyn Error>> {
    record_all(std::slice::from_ref(input), seed)
}

/// Record `inputs` in order in one root; the reply is the last one's.
fn record_all(
    inputs: &[Value],
    seed: &[(&str, &str)],
) -> Result<(BTreeMap<String, String>, Value), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let root_path = fs::canonicalize(root.path())?;
    let vars = |key: &str| match key {
        "OVERBRIDGE_ROOT" => Some(root_path.display().to_string()),
        "OVERBRIDGE_NAME" => Some("ws1".to_owned()),
        "OVERBRIDGE_NO_HOOK_TIMING" => Some("1".to_owned()),
        _ => None,
    };
    let env = Env::from_vars(&vars, Path::new("/nonexistent"));

    fs::create_dir_all(env.meta())?;

    for (path, text) in seed {
        let file = env.meta().join(path);

        fs::create_dir_all(file.parent().ok_or_else(|| io::Error::other("no parent"))?)?;
        fs::write(file, text)?;
    }

    let client = Client::from_env(
        vars,
        0,
        &root_path,
        vec!["true".to_owned()],
        SystemTime::now(),
    );
    let post = |_: &str| false;
    // an unresponsive server: the client claims the start and the fake spawn does nothing
    let notify = |ws: &str| client.notify_refresh_with(ws, &NotifyOptions::default(), |_| Ok(()));
    let spawn = |_: &str| ();

    let ports = Ports {
        now: &now_ms,
        post: &post,
        notify_refresh: &notify,
        spawn_refresh: &spawn,
        background: &Vec::new,
        diagnostics: &|_, _| None,
    };
    let reply = inputs.iter().fold(None, |_, input| {
        run(&env, input, &ports, &mut Timer::start())
    });

    let reply = match reply {
        Some(record) => serde_json::from_str(&record.to_json())?,
        None => Value::Null,
    };

    Ok((snapshot(&env.meta())?, reply))
}

fn call(event: &str, agent: &str, id: &str, command: &str) -> Value {
    serde_json::json!({
        "hook_event_name": event,
        "agent_id": agent,
        "tool_use_id": id,
        "tool_name": "Bash",
        "tool_input": {"command": command},
    })
}

fn action_after(inputs: &[Value]) -> Result<Option<String>, Box<dyn Error>> {
    let (files, _) = record_all(inputs, &[])?;
    let card = files.get("agent/ws1.json").ok_or("no card")?;

    // the snapshot masks the times, so the card is not JSON to parse
    Ok(card
        .split_once(r#""action":""#)
        .and_then(|(_, rest)| rest.split('"').next())
        .map(str::to_owned))
}

#[rstest::rstest]
#[case::the_server_takes_it(true, 0)]
#[case::no_server(false, 1)]
fn the_top_refresh_is_spawned_only_when_the_server_does_not_take_it(
    #[case] taken: bool,
    #[case] spawned: usize,
) {
    let root = tempfile::tempdir().unwrap();
    let root_path = fs::canonicalize(root.path()).unwrap();
    let vars = |key: &str| match key {
        "OVERBRIDGE_ROOT" => Some(root_path.display().to_string()),
        "OVERBRIDGE_NAME" => Some("ws1".to_owned()),
        "OVERBRIDGE_NO_HOOK_TIMING" => Some("1".to_owned()),
        _ => None,
    };
    let env = Env::from_vars(&vars, Path::new("/nonexistent"));
    fs::create_dir_all(env.meta()).unwrap();
    let starts = std::cell::Cell::new(0_usize);
    let ports = Ports {
        now: &now_ms,
        post: &|_| false,
        notify_refresh: &|_| taken,
        spawn_refresh: &|_| starts.set(starts.get().saturating_add(1_usize)),
        background: &Vec::new,
        diagnostics: &|_, _| None,
    };

    run(
        &env,
        &call("PostToolUse", "", "t1", "ls"),
        &ports,
        &mut Timer::start(),
    );

    assert_eq!(starts.get(), spawned);
}

const ONE_WORKSPACE: &str = r#"{"version":1,"workspaces":{"ws1":{}}}"#;

fn launch(agent_id: &str, status: &str) -> Value {
    serde_json::json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "Agent",
        "tool_use_id": "t1",
        "tool_response": {"status": status, "agentId": agent_id, "description": "scan the logs"},
    })
}

fn stopped(agent_id: &str) -> Value {
    serde_json::json!({"hook_event_name": "SubagentStop", "agent_id": agent_id})
}

#[rstest::rstest]
#[case::background(vec![launch("a1", "async_launched"), stopped("a1")], 1)]
#[case::stopped_twice(vec![launch("a1", "async_launched"), stopped("a1"), stopped("a1")], 1)]
#[case::foreground(vec![launch("a1", "completed"), stopped("a1")], 0)]
#[case::still_running(vec![launch("a1", "async_launched")], 0)]
#[case::another_agent_stopped(vec![launch("a1", "async_launched"), stopped("a2")], 0)]
fn a_finished_background_agent_raises_one_event_and_one_task(
    #[case] inputs: Vec<Value>,
    #[case] raised: usize,
) {
    let (files, _) = record_all(&inputs, &[("state.json", ONE_WORKSPACE)]).unwrap();
    let state = &files["state.json"];
    let inbox = files.get("inbox/ws1.json").map_or("", String::as_str);

    assert_eq!(
        inbox
            .matches("background agent finished: scan the logs")
            .count(),
        raised
    );
    assert_eq!(state.matches("background agent finished").count(), raised);
}

#[test]
fn a_check_shows_until_every_outstanding_check_returns() {
    let mut events = vec![
        call("PreToolUse", "", "t1", "overbridge check app -- pnpm lint"),
        call("PreToolUse", "", "t2", "overbridge check app -- vitest run"),
        call("PostToolUse", "", "t1", "overbridge check app -- pnpm lint"),
    ];

    assert_eq!(
        action_after(&events).unwrap().as_deref(),
        Some("checking:vitest-run")
    );

    events.push(call(
        "PostToolUse",
        "",
        "t2",
        "overbridge check app -- vitest run",
    ));

    assert_eq!(action_after(&events).unwrap(), None);
}

#[test]
fn a_working_subagent_hides_a_blocked_check() {
    let start = |event: &str| serde_json::json!({"hook_event_name": event, "agent_id": "a1"});
    let check = call("PreToolUse", "", "t1", "overbridge check app -- pnpm lint");

    assert_eq!(
        action_after(&[check.clone(), start("SubagentStart")]).unwrap(),
        None
    );
    assert_eq!(
        action_after(&[check, start("SubagentStart"), start("SubagentStop")])
            .unwrap()
            .as_deref(),
        Some("checking:lint")
    );
    // the other way round: the subagent is the one blocked while the main agent thinks
    assert_eq!(
        action_after(&[
            start("SubagentStart"),
            call(
                "PreToolUse",
                "a1",
                "t2",
                "overbridge check app -- pnpm lint"
            ),
        ])
        .unwrap(),
        None
    );
}

#[test]
fn a_subagent_still_on_a_check_keeps_it_after_the_main_turn_ends() {
    let events = [
        serde_json::json!({"hook_event_name": "SubagentStart", "agent_id": "a1"}),
        call(
            "PreToolUse",
            "a1",
            "t1",
            "overbridge check app -- pnpm lint",
        ),
        serde_json::json!({"hook_event_name": "Stop"}),
    ];

    assert_eq!(
        action_after(&events).unwrap().as_deref(),
        Some("checking:lint")
    );
}

#[rstest]
#[case::auto_mode_denial(serde_json::json!({"hook_event_name": "PermissionDenied", "tool_use_id": "t1"}))]
#[case::refused_in_a_batch(serde_json::json!({"hook_event_name": "PostToolBatch", "tool_calls": [{"tool_use_id": "t1"}]}))]
#[case::interrupt(serde_json::json!({"hook_event_name": "Interrupt"}))]
#[case::resume(serde_json::json!({"hook_event_name": "SessionStart", "source": "resume"}))]
fn a_call_that_never_returned_is_dropped(#[case] ending: Value) {
    let check = call("PreToolUse", "", "t1", "overbridge check app -- pnpm lint");
    let next = call("PostToolUse", "", "t2", "ls");

    assert_eq!(action_after(&[check, ending, next]).unwrap(), None);
}

#[rstest]
#[case::interrupt(serde_json::json!({"hook_event_name": "Interrupt"}))]
#[case::resume(serde_json::json!({"hook_event_name": "SessionStart", "source": "resume"}))]
#[case::task_stop(serde_json::json!({"hook_event_name": "PostToolUse", "tool_name": "TaskStop", "tool_input": {"task_id": "a1"}}))]
fn a_killed_subagent_no_longer_counts_as_working(#[case] ending: Value) {
    let events = [
        serde_json::json!({"hook_event_name": "SubagentStart", "agent_id": "a1"}),
        ending,
        call("PreToolUse", "", "t1", "overbridge check app -- pnpm lint"),
    ];

    assert_eq!(
        action_after(&events).unwrap().as_deref(),
        Some("checking:lint")
    );
}

#[test]
fn a_subagent_that_outlives_an_interrupt_counts_again_on_its_next_call() {
    let events = [
        serde_json::json!({"hook_event_name": "SubagentStart", "agent_id": "a1"}),
        serde_json::json!({"hook_event_name": "Interrupt"}),
        call("PreToolUse", "a1", "t1", "ls"),
        call("PostToolUse", "a1", "t1", "ls"),
        call("PreToolUse", "", "t2", "overbridge check app -- pnpm lint"),
    ];

    assert_eq!(action_after(&events).unwrap(), None);
}

#[test]
fn a_background_subagent_keeps_working_through_an_interrupt() {
    let events = [
        serde_json::json!({"hook_event_name": "SubagentStart", "agent_id": "a1"}),
        serde_json::json!({
            "hook_event_name": "PostToolUse",
            "tool_name": "Agent",
            "tool_response": {"status": "async_launched", "agentId": "a1"},
        }),
        serde_json::json!({"hook_event_name": "Interrupt"}),
        call("PreToolUse", "", "t1", "overbridge check app -- pnpm lint"),
    ];

    assert_eq!(action_after(&events).unwrap(), None);
}

#[test]
fn an_open_question_stays_waiting_until_its_own_call_ends() {
    let seed = format!(
        r#"{{"state":"waiting","at":{},"tool":"AskUserQuestion"}}"#,
        // old enough that an unchanged state is written again
        now_ms() - 5_000
    );
    let cases = [
        ("PostToolUse", "REPL", "waiting"),
        ("PostToolUseFailure", "Bash", "waiting"),
        ("Notification", "", "waiting"),
        ("Notification", "Bash", "waiting"),
        ("PermissionRequest", "Bash", "waiting"),
        ("PostToolUse", "AskUserQuestion", "busy"),
        ("UserPromptSubmit", "", "busy"),
    ];

    for (event, tool, want) in cases {
        let input = serde_json::json!({
            "hook_event_name": event,
            "tool_name": tool,
            "notification_type": "permission_prompt",
        });
        let (files, _) = record_over(&input, &[("agent/ws1.json", &seed)]).unwrap();
        let card = &files["agent/ws1.json"];

        assert!(
            card.contains(&format!(r#""state":"{want}""#)),
            "{event} {tool}: {card}"
        );
        assert_eq!(
            card.contains(r#""tool":"AskUserQuestion""#),
            want == "waiting",
            "{event} {tool}: {card}"
        );
    }
}

#[rstest::rstest]
#[case::interrupted_question("Interrupt", "AskUserQuestion", "AskUserQuestion", "idle")]
#[case::interrupted_permission("Interrupt", "Bash", "", "waiting")]
#[case::question_failed_by_esc("PostToolUseFailure", "AskUserQuestion", "AskUserQuestion", "idle")]
#[case::question_right_after_a_prompt("PermissionRequest", "Bash", "AskUserQuestion", "waiting")]
fn an_interrupt_or_a_new_question_over_a_prompt(
    #[case] event: &str,
    #[case] open: &str,
    #[case] tool: &str,
    #[case] want: &str,
) {
    // just written, so an unchanged state would not be written again
    let seed = format!(
        r#"{{"state":"waiting","at":{},"tool":"{open}"}}"#,
        now_ms()
    );
    let input = serde_json::json!({
        "hook_event_name": event,
        "tool_name": tool,
        "is_interrupt": event == "PostToolUseFailure",
    });
    let (files, _) = record_over(&input, &[("agent/ws1.json", &seed)]).unwrap();
    let card = &files["agent/ws1.json"];

    assert!(card.contains(&format!(r#""state":"{want}""#)), "{card}");

    if event == "PermissionRequest" {
        assert!(card.contains(r#""tool":"AskUserQuestion""#), "{card}");
    }
}

#[rstest::rstest]
#[case::failure_first(["PostToolUseFailure", "Interrupt"])]
#[case::interrupt_first(["Interrupt", "PostToolUseFailure"])]
fn esc_on_a_question_leaves_the_card_idle_in_either_order(#[case] events: [&str; 2]) {
    let seed = format!(
        r#"{{"state":"waiting","at":{},"tool":"AskUserQuestion"}}"#,
        now_ms()
    );
    let card = events.iter().fold(seed, |card, event| {
        let input = serde_json::json!({
            "hook_event_name": event,
            "tool_name": "AskUserQuestion",
            "is_interrupt": true,
        });
        let (mut files, _) = record_over(&input, &[("agent/ws1.json", &card)]).unwrap();

        files.remove("agent/ws1.json").unwrap_or(card)
    });

    assert!(card.contains(r#""state":"idle""#), "{card}");
}

#[rstest::rstest]
#[case::a_mod_holds_it("toolu_plugin_1", true)]
#[case::the_agent_asked_it("toolu_1", false)]
fn only_a_held_question_marks_the_workspace_while_it_is_open(#[case] id: &str, #[case] held: bool) {
    let input = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "AskUserQuestion",
        "tool_use_id": id,
    });

    let (files, _) = record(&input).unwrap();

    assert_eq!(files.contains_key("agent/ws1.held/toolu_plugin_1"), held);
    assert_eq!(files.contains_key("agent/ws1.unanswered"), held);
}

#[test]
fn a_turn_ending_under_a_held_question_keeps_the_card_waiting_and_is_not_sent_back() {
    let folder = tempfile::tempdir().unwrap();
    let transcript = folder.path().join("t.jsonl");
    let line = serde_json::json!({
        "type": "assistant",
        "message": {"content": [{"type": "text", "text": "Which one should I use?"}]},
    });
    fs::write(&transcript, format!("{line}\n")).unwrap();
    let input = serde_json::json!({"hook_event_name": "Stop", "transcript_path": transcript});

    let (files, reply) = record_over(&input, &[("agent/ws1.held/toolu_plugin_1", "")]).unwrap();

    assert!(files["agent/ws1.json"].contains(r#""state":"waiting""#));
    assert_eq!(reply["decision"], Value::Null);
}

#[rstest::rstest]
#[case::closed_without_an_answer(
    serde_json::json!({"hook_event_name": "UserPromptSubmit", "prompt": "overbridge-question-unanswered toolu_plugin_1: dismissed"}),
    false
)]
#[case::session_resumed(serde_json::json!({"hook_event_name": "SessionStart", "source": "resume"}), true)]
fn an_open_question_that_can_no_longer_be_answered_is_recorded_unanswered(
    #[case] input: Value,
    #[case] asks_again: bool,
) {
    let asked = "{\"at\":1,\"event\":\"asked\",\"id\":\"toolu_plugin_1\",\"questions\":[{\"question\":\"Red or blue?\"}]}\n";

    let (files, _) = record_over(&input, &[("asks/ws1.jsonl", asked)]).unwrap();

    assert!(files["asks/ws1.jsonl"].contains(r#""event":"unanswered","id":"toolu_plugin_1""#));
    assert!(files.contains_key("agent/ws1.unanswered"));
    let woken = files
        .iter()
        .any(|(name, text)| name.starts_with("inbox/") && text.contains("Red or blue?"));
    assert_eq!(woken, asks_again);
}

#[rstest::rstest]
#[case::already_answered("toolu_plugin_1", "answered")]
#[case::not_held_by_a_mod("toolu_1", "asked")]
fn a_restart_leaves_a_settled_or_older_question_alone(#[case] id: &str, #[case] last: &str) {
    let row = |event: &str| serde_json::json!({"at": 1, "event": event, "id": id});
    let log = format!("{}\n{}\n", row("asked"), row(last));
    let input = serde_json::json!({"hook_event_name": "SessionStart", "source": "resume"});

    let (files, _) = record_over(&input, &[("asks/ws1.jsonl", &log)]).unwrap();

    assert_eq!(files["asks/ws1.jsonl"], log);
    assert!(!files.contains_key("agent/ws1.unanswered"));
}

#[rstest::rstest]
#[case::refused("PostToolUseFailure", serde_json::json!({}))]
#[case::no_answers("PostToolUse", serde_json::json!({"answers": {}}))]
fn a_held_question_that_ends_without_an_answer_is_recorded_unanswered(
    #[case] event: &str,
    #[case] response: Value,
) {
    let input = serde_json::json!({
        "hook_event_name": event,
        "tool_name": "AskUserQuestion",
        "tool_use_id": "toolu_plugin_1",
        "tool_response": response,
    });

    let (files, _) = record(&input).unwrap();

    assert!(files["asks/ws1.jsonl"].contains(r#""event":"unanswered""#));
}

#[test]
fn a_timed_out_question_marks_the_workspace_and_tells_the_agent_not_to_assume() {
    let input = serde_json::json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "AskUserQuestion",
        "tool_response": {"answers": {}, "afkTimeoutMs": 60000},
    });

    let (files, reply) = record(&input).unwrap();

    assert!(files.contains_key("agent/ws1.unanswered"));
    let context = reply["hookSpecificOutput"]["additionalContext"].as_str();
    assert!(context.is_some_and(|text| text.contains("Do not assume an answer")));
}

#[rstest::rstest]
#[case::question("Which database should I use?", true)]
#[case::ship_offer("Want me to ship it?", false)]
fn a_turn_ending_on_a_question_in_text_marks_the_workspace_unless_it_offers_to_ship(
    #[case] said: &str,
    #[case] marked: bool,
) {
    let folder = tempfile::tempdir().unwrap();
    let transcript = folder.path().join("t.jsonl");
    let line = serde_json::json!({
        "type": "assistant",
        "message": {"content": [{"type": "text", "text": said}]},
    });
    fs::write(&transcript, format!("{line}\n")).unwrap();
    let input = serde_json::json!({"hook_event_name": "Stop", "transcript_path": transcript});

    let (files, reply) = record(&input).unwrap();

    assert_eq!(reply["decision"], "block");
    assert_eq!(files.contains_key("agent/ws1.unanswered"), marked);
}

#[test]
fn a_question_ending_a_stop_already_sent_back_still_marks_the_workspace() {
    let folder = tempfile::tempdir().unwrap();
    let transcript = folder.path().join("t.jsonl");
    let line = serde_json::json!({
        "type": "assistant",
        "message": {"content": [{"type": "text", "text": "Should I drop the old table?"}]},
    });
    fs::write(&transcript, format!("{line}\n")).unwrap();
    let input = serde_json::json!({
        "hook_event_name": "Stop",
        "stop_hook_active": true,
        "transcript_path": transcript,
    });

    let (files, _) = record(&input).unwrap();

    assert!(files.contains_key("agent/ws1.unanswered"));
}

#[test]
fn a_plan_prompt_clears_on_the_next_finished_call() {
    let seed = format!(
        r#"{{"state":"waiting","at":{},"tool":"ExitPlanMode"}}"#,
        now_ms()
    );
    let input = serde_json::json!({"hook_event_name": "PostToolUse", "tool_name": "Read"});
    let (files, _) = record_over(&input, &[("agent/ws1.json", &seed)]).unwrap();
    let card = &files["agent/ws1.json"];

    assert!(card.contains(r#""state":"busy""#), "{card}");
}

#[test]
fn handled_events_write_what_typescript_wrote() {
    let mut checked = Vec::new();

    for (name, case) in fixtures().unwrap() {
        let input = &case["input"];

        if route(input) == Route::Exec {
            continue;
        }

        let want: BTreeMap<String, String> = case["expect"]["files"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.as_str().unwrap().to_owned()))
            .collect();

        let (files, reply) = record(input).unwrap();

        assert_eq!(files, want, "fixture {name}");
        assert_eq!(reply, case["expect"]["reply"], "fixture {name} reply");
        checked.push(name);
    }

    assert_eq!(
        checked,
        [
            "interrupt",
            "notification-idle",
            "notification-permission",
            "permission-denied",
            "post-compact",
            "post-tool-batch",
            "post-tool-use-agent-background",
            "post-tool-use-ask-timed-out",
            "post-tool-use-ask",
            "post-tool-use-bash-cat",
            "post-tool-use-bash-rg",
            "post-tool-use-bash",
            "post-tool-use-cron-create",
            "post-tool-use-edit",
            "post-tool-use-failure",
            "pre-compact-manual",
            "pre-tool-use-ask-held",
            "pre-tool-use-bash",
            "pre-tool-use-read",
            "session-end",
            "session-start-resume",
            "session-start-startup",
            "stop-failure-login",
            "stop",
            "subagent-start",
            "subagent-stop",
            "user-prompt-submit-secret",
            "user-prompt-submit-slash",
            "user-prompt-submit-watch",
            "user-prompt-submit"
        ],
        "the handled fixtures"
    );
}

#[test]
fn a_continued_stop_is_still_held_on_an_open_task() {
    let state = r#"{"workspaces":{"ws1":{"tasks":[{"id":1,"title":"ship it","kind":"impl","created":"t0"}]}}}"#;
    let input = serde_json::json!({"hook_event_name": "Stop", "stop_hook_active": true});
    let (files, reply) = record_over(&input, &[("state.json", state)]).expect("record");

    assert_eq!(reply["decision"], "block");
    assert!(
        reply["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("#1 impl ship it"))
    );
    assert!(files["agent/ws1.json"].contains(r#""state":"busy""#));
}

#[test]
fn a_new_chain_forgets_the_holds_of_the_one_before() {
    let state = r#"{"workspaces":{"ws1":{"tasks":[{"id":1,"title":"ship it","kind":"impl","created":"t0"}]}}}"#;
    let input = serde_json::json!({"hook_event_name": "Stop", "stop_hook_active": false});
    let (files, reply) =
        record_over(&input, &[("state.json", state), ("agent/ws1.holds", "3")]).expect("record");

    assert_eq!(reply["decision"], "block");
    assert_eq!(files["agent/ws1.holds"], "1");
}

#[test]
fn no_recorded_event_runs_typescript() {
    let exec: Vec<String> = fixtures()
        .unwrap()
        .into_iter()
        .filter(|(_, case)| route(&case["input"]) == Route::Exec)
        .map(|(name, _)| name)
        .collect();

    assert_eq!(exec, Vec::<String>::new());
}

#[test]
fn fixtures_cover_every_hook_event() {
    let mut recorded: Vec<String> = fixtures()
        .unwrap()
        .iter()
        .map(|(_, code)| {
            code["input"]["hook_event_name"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();

    recorded.sort();
    recorded.dedup();

    let mut want = [
        "Interrupt",
        "Notification",
        "PermissionDenied",
        "PostCompact",
        "PostToolBatch",
        "PostToolUse",
        "PostToolUseFailure",
        "PreCompact",
        "PreToolUse",
        "SessionEnd",
        "SessionStart",
        "Stop",
        "StopFailure",
        "SubagentStart",
        "SubagentStop",
        "UserPromptSubmit",
    ]
    .map(str::to_owned);

    want.sort();

    assert_eq!(recorded, want);

    for name in &recorded {
        let event: Result<ob_proto::hook::Event, _> =
            serde_json::from_value(Value::String(name.clone()));

        assert!(event.is_ok(), "{name} is not a hook::Event");
    }
}
