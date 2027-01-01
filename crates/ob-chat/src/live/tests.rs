use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::json;

use super::*;

fn heard(stream: &mut LiveStream, line: &Value) -> Vec<ChatEvent> {
    stream.hear(&line.to_string()).events
}

fn asked(tool: &str, input: &Value) -> LiveStream {
    let mut stream = LiveStream::default();
    heard(
        &mut stream,
        &json!({"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":tool,"input":input}}),
    );
    stream
}

fn written(stream: &mut LiveStream, command: ChatCommand) -> Value {
    let (line, _) = stream.command(command).unwrap();
    serde_json::from_str(&line).unwrap()
}

#[test]
fn streamed_text_is_not_repeated_by_the_full_message() {
    let mut stream = LiveStream::default();
    let mut got = Vec::new();
    for line in [
        json!({"type":"stream_event","event":{"type":"message_start","message":{"id":"m1"}}}),
        json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"hel"}}}),
        json!({"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"hello"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}),
    ] {
        got.extend(heard(&mut stream, &line));
    }

    assert_eq!(
        got,
        [
            ChatEvent::Assistant {
                id: "m1".to_owned(),
                text: "hel".to_owned()
            },
            ChatEvent::ToolStart {
                id: "t1".to_owned(),
                parent: None,
                name: "Bash".to_owned(),
                input: "ls".to_owned(),
                reason: String::new()
            },
        ]
    );
}

#[test]
fn a_subagent_shows_its_calls_under_the_parent_and_no_text() {
    let line = json!({"type":"assistant","parent_tool_use_id":"a1","message":{"id":"m2","content":[{"type":"text","text":"inner"},{"type":"tool_use","id":"t2","name":"Read","input":{"file_path":"f"}}]}});

    assert_eq!(
        heard(&mut LiveStream::default(), &line),
        [ChatEvent::ToolStart {
            id: "t2".to_owned(),
            parent: Some("a1".to_owned()),
            name: "Read".to_owned(),
            input: "f".to_owned(),
            reason: String::new()
        }]
    );
}

#[rstest]
#[case::its_result(json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}))]
#[case::its_task_ends(json!({"type":"system","subtype":"task_notification","task_id":"k1"}))]
#[case::the_turn_ends(json!({"type":"result"}))]
fn a_shell_command_is_listed_only_while_it_runs(#[case] end: Value) {
    let mut stream = LiveStream::default();
    heard(
        &mut stream,
        &json!({"type":"system","subtype":"task_started","task_type":"local_bash","task_id":"k1","tool_use_id":"t1"}),
    );
    let running: Vec<(String, String)> = stream
        .commands()
        .map(|(call, task)| (call.to_owned(), task.to_owned()))
        .collect();

    heard(&mut stream, &end);

    assert_eq!(
        (running, stream.commands().count()),
        (vec![("t1".to_owned(), "k1".to_owned())], 0)
    );
}

#[test]
fn a_repeated_init_reports_the_session_once() {
    let mut stream = LiveStream::default();
    let init = json!({"type":"system","subtype":"init","session_id":"s1","model":"m","permissionMode":"plan"});

    assert_eq!(
        (
            heard(&mut stream, &init).len(),
            heard(&mut stream, &init).len()
        ),
        (1, 0)
    );
}

#[rstest]
#[case::clear(json!({"type":"conversation_reset","trigger":"clear"}), ChatEvent::Cleared)]
#[case::compact(json!({"type":"system","subtype":"compact_boundary"}), ChatEvent::Compacted)]
fn a_conversation_command_says_what_it_did(#[case] line: Value, #[case] want: ChatEvent) {
    assert_eq!(heard(&mut LiveStream::default(), &line), [want]);
}

#[rstest]
#[case::success(json!({"type":"result","is_error":false,"result":"done"}), vec![ChatEvent::TurnEnd { failed: false }])]
#[case::failure(
    json!({"type":"result","is_error":true,"result":"no credit"}),
    vec![ChatEvent::Error { text: "no credit".to_owned() }, ChatEvent::TurnEnd { failed: true }]
)]
#[case::no_text(
    json!({"type":"result","is_error":true,"subtype":"error_max_turns"}),
    vec![ChatEvent::Error { text: "error_max_turns".to_owned() }, ChatEvent::TurnEnd { failed: true }]
)]
fn a_result_ends_the_turn(#[case] line: Value, #[case] want: Vec<ChatEvent>) {
    assert_eq!(heard(&mut LiveStream::default(), &line), want);
}

#[rstest]
#[case::allow(
    ChatCommand::PermissionReply { request: "r1".to_owned(), verdict: Verdict::Allow, mode: None, message: None, command: None },
    json!({"behavior":"allow","updatedInput":{"command":"ls"}})
)]
#[case::allow_into_a_mode(
    ChatCommand::PermissionReply { request: "r1".to_owned(), verdict: Verdict::Allow, mode: Some(PermissionMode::AcceptEdits), message: None, command: None },
    json!({"behavior":"allow","updatedInput":{"command":"ls"},"updatedPermissions":[{"type":"setMode","mode":"acceptEdits","destination":"session"}]})
)]
#[case::deny(
    ChatCommand::PermissionReply { request: "r1".to_owned(), verdict: Verdict::Deny, mode: None, message: Some("not that".to_owned()), command: None },
    json!({"behavior":"deny","message":"not that"})
)]
fn a_permission_reply_answers_the_waiting_call(#[case] command: ChatCommand, #[case] want: Value) {
    let mut stream = asked("Bash", &json!({"command":"ls"}));

    assert_eq!(written(&mut stream, command)["response"]["response"], want);
}

#[test]
fn an_edited_command_runs_in_place_of_the_asked_one() {
    let mut stream = asked("Bash", &json!({"command":"git push","timeout":5}));
    let command = ChatCommand::PermissionReply {
        request: "r1".to_owned(),
        verdict: Verdict::Allow,
        mode: None,
        message: None,
        command: Some("git push --dry-run".to_owned()),
    };

    assert_eq!(
        written(&mut stream, command)["response"]["response"]["updatedInput"],
        json!({"command":"git push --dry-run","timeout":5})
    );
}

#[test]
fn a_command_cannot_be_added_to_a_tool_that_runs_none() {
    let mut stream = asked("Read", &json!({"file_path":"f"}));
    let command = ChatCommand::PermissionReply {
        request: "r1".to_owned(),
        verdict: Verdict::Allow,
        mode: None,
        message: None,
        command: Some("ls".to_owned()),
    };

    assert_eq!(
        stream.command(command),
        Err(Refused::NoCommand("r1".to_owned()))
    );
    assert_eq!(stream.permissions().count(), 1);
}

fn send(stream: &mut LiveStream, text: &str) -> String {
    stream
        .command(ChatCommand::Send {
            text: text.to_owned(),
        })
        .unwrap()
        .0
}

/// The content of each user line, or the subtype of each control line.
fn gist(lines: &str) -> Vec<String> {
    lines
        .lines()
        .map(|line| {
            let line: Value = serde_json::from_str(line).unwrap();
            let said = &line["message"]["content"];
            said.as_str()
                .or_else(|| line["request"]["subtype"].as_str())
                .unwrap()
                .to_owned()
        })
        .collect()
}

fn ended(stream: &mut LiveStream) -> (Vec<ChatEvent>, Vec<String>) {
    result_of(stream, "success")
}

/// The end an interrupted turn reports.
fn interrupted(stream: &mut LiveStream) -> (Vec<ChatEvent>, Vec<String>) {
    result_of(stream, "error_during_execution")
}

fn result_of(stream: &mut LiveStream, subtype: &str) -> (Vec<ChatEvent>, Vec<String>) {
    let heard = stream.hear(
        &json!({"type":"result","is_error":subtype != "success","subtype":subtype}).to_string(),
    );

    (heard.events, gist(&heard.reply.unwrap_or_default()))
}

fn queued(stream: &LiveStream) -> Vec<&str> {
    stream.queued().collect()
}

#[test]
fn a_message_sent_mid_turn_goes_when_the_turn_ends_one_a_turn() {
    let mut stream = LiveStream::default();

    let written = ["a", "b", "c"].map(|text| gist(&send(&mut stream, text)));
    let turns = [
        ended(&mut stream).1,
        ended(&mut stream).1,
        ended(&mut stream).1,
    ];

    assert_eq!(written, [vec!["a".to_owned()], Vec::new(), Vec::new()]);
    assert_eq!(
        turns,
        [vec!["b".to_owned()], vec!["c".to_owned()], Vec::new()]
    );
    assert!(!stream.turning());
}

#[test]
fn send_now_interrupts_and_the_message_follows_without_an_error() {
    let mut stream = LiveStream::default();
    send(&mut stream, "a");
    send(&mut stream, "b");

    let (line, _) = stream.command(ChatCommand::SendNow).unwrap();

    assert_eq!(gist(&line), ["interrupt"]);
    assert_eq!(
        interrupted(&mut stream),
        (
            vec![ChatEvent::TurnEnd { failed: false }],
            vec!["b".to_owned()]
        )
    );
}

#[test]
fn a_stop_keeps_the_queue_until_the_next_send() {
    let mut stream = LiveStream::default();
    send(&mut stream, "a");
    send(&mut stream, "b");
    stream.command(ChatCommand::Interrupt).unwrap();

    let released = interrupted(&mut stream).1;
    let held = queued(&stream).join(",");
    let next = gist(&send(&mut stream, "c"));

    assert_eq!((released, held.as_str()), (Vec::new(), "b"));
    assert_eq!((next, queued(&stream)), (vec!["b".to_owned()], vec!["c"]));
}

#[test]
fn a_failure_that_beat_the_stop_still_holds_the_queue() {
    let mut stream = LiveStream::default();
    send(&mut stream, "a");
    send(&mut stream, "b");
    stream.command(ChatCommand::SendNow).unwrap();

    let (events, released) = result_of(&mut stream, "error_max_turns");

    assert_eq!(events.last(), Some(&ChatEvent::TurnEnd { failed: true }));
    assert_eq!((released, queued(&stream)), (Vec::new(), vec!["b"]));
}

#[test]
fn a_full_input_keeps_the_message_for_the_next_send() {
    let mut stream = LiveStream::default();
    send(&mut stream, "a");
    send(&mut stream, "b");
    stream.reading(false);

    let released = ended(&mut stream).1;
    let kept = queued(&stream).join(",");
    stream.reading(true);

    assert_eq!((released, kept.as_str()), (Vec::new(), "b"));
    assert_eq!(gist(&send(&mut stream, "c")), ["b"]);
}

#[test]
fn a_full_queue_refuses_the_next_message() {
    let mut stream = LiveStream::default();
    send(&mut stream, "running");
    for _ in 0..32 {
        send(&mut stream, "waits");
    }

    let refused = stream.command(ChatCommand::Send {
        text: "one more".to_owned(),
    });

    assert_eq!(
        (refused, queued(&stream).len()),
        (Err(Refused::QueueFull), 32)
    );
}

#[test]
fn unqueue_drops_the_oldest_and_refuses_an_empty_queue() {
    let mut stream = LiveStream::default();
    send(&mut stream, "a");
    send(&mut stream, "b");

    stream.command(ChatCommand::Unqueue).unwrap();

    assert_eq!(
        [ChatCommand::Unqueue, ChatCommand::SendNow].map(|command| stream.command(command)),
        [Err(Refused::NothingQueued), Err(Refused::NothingQueued)]
    );
}

#[test]
fn a_model_pick_waits_for_the_turn_to_end_and_goes_before_the_queued_message() {
    let mut stream = LiveStream::default();
    send(&mut stream, "a");
    send(&mut stream, "b");
    let pick = ChatCommand::SetModel {
        model: Some("haiku".to_owned()),
        effort: Some("default".to_owned()),
    };

    let (now, _) = stream.command(pick).unwrap();
    let heard = stream.hear(&json!({"type":"result","is_error":false}).to_string());
    let lines: Vec<Value> = heard
        .reply
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();

    assert_eq!(now, "");
    assert_eq!(
        lines[0]["request"],
        json!({"subtype":"set_model","model":"haiku"})
    );
    assert_eq!(
        lines[1]["request"],
        json!({"subtype":"apply_flag_settings","settings":{"effortLevel":null}})
    );
    assert_eq!(lines[2]["message"]["content"], "b");
}

#[test]
fn a_question_reply_adds_the_answers_to_the_input() {
    let mut stream = asked(
        "AskUserQuestion",
        &json!({"questions":[{"question":"Which?"}]}),
    );
    let command = ChatCommand::QuestionReply {
        request: "r1".to_owned(),
        answers: [("Which?".to_owned(), "A".to_owned())].into(),
        response: None,
    };

    assert_eq!(
        written(&mut stream, command)["response"]["response"]["updatedInput"],
        json!({"questions":[{"question":"Which?"}],"answers":{"Which?":"A"}})
    );
}

#[test]
fn a_reply_in_words_is_sent_as_the_response() {
    let mut stream = asked("AskUserQuestion", &json!({"questions":[]}));
    let command = ChatCommand::QuestionReply {
        request: "r1".to_owned(),
        answers: BTreeMap::new(),
        response: Some("neither".to_owned()),
    };

    assert_eq!(
        written(&mut stream, command)["response"]["response"]["updatedInput"],
        json!({"questions":[],"answers":{},"response":"neither"})
    );
}

#[rstest]
#[case::unknown_request("Bash", "r2")]
#[case::a_question_is_not_a_permission("AskUserQuestion", "r1")]
fn a_reply_to_nothing_waiting_is_refused(#[case] tool: &str, #[case] request: &str) {
    let mut stream = asked(tool, &json!({}));
    let command = ChatCommand::PermissionReply {
        request: request.to_owned(),
        verdict: Verdict::Allow,
        mode: None,
        message: None,
        command: None,
    };

    assert_eq!(
        stream.command(command),
        Err(Refused::NotWaiting(request.to_owned()))
    );
}

#[test]
fn a_mode_change_is_a_control_request() {
    let command = ChatCommand::SetPermissionMode {
        mode: PermissionMode::AcceptEdits,
    };

    assert_eq!(
        written(&mut LiveStream::default(), command),
        json!({"type":"control_request","request_id":"ob-1","request":{"subtype":"set_permission_mode","mode":"acceptEdits"}})
    );
}

#[test]
fn a_request_the_host_cannot_serve_is_answered_with_an_error() {
    let line =
        json!({"type":"control_request","request_id":"h1","request":{"subtype":"hook_callback"}});
    let reply = LiveStream::default().hear(&line.to_string()).reply.unwrap();

    assert_eq!(
        serde_json::from_str::<Value>(&reply).unwrap()["response"]["subtype"],
        "error"
    );
}

#[test]
fn a_mode_change_reports_the_session_again() {
    let mut stream = LiveStream::default();
    heard(
        &mut stream,
        &json!({"type":"system","subtype":"init","session_id":"s1","model":"m","permissionMode":"plan"}),
    );

    assert_eq!(
        heard(
            &mut stream,
            &json!({"type":"system","subtype":"status","permissionMode":"acceptEdits"})
        ),
        [ChatEvent::Session {
            id: "s1".to_owned(),
            model: "m".to_owned(),
            mode: "acceptEdits".to_owned()
        }]
    );
}

#[test]
fn a_background_script_does_not_end_at_its_receipt() {
    let mut stream = LiveStream::default();
    heard(
        &mut stream,
        &json!({"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"a","name":"REPL","input":{}}]}}),
    );
    let receipt = json!({"type":"user","tool_use_result":{"asyncDispatched":true,"evalId":1},"message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"(dispatched #1)"}]}});

    assert_eq!(heard(&mut stream, &receipt), []);
}

#[test]
fn a_turn_that_fails_on_its_own_keeps_the_queue() {
    let mut stream = LiveStream::default();
    send(&mut stream, "a");
    send(&mut stream, "b");

    let released = stream
        .hear(r#"{"type":"result","subtype":"error_during_execution","is_error":true}"#)
        .reply;

    assert_eq!((released, queued(&stream)), (None, vec!["b"]));
}

#[test]
fn a_background_subagents_call_begins_no_turn() {
    let mut stream = LiveStream::default();
    let line = json!({"type":"assistant","parent_tool_use_id":"a1","message":{"id":"m","content":[{"type":"tool_use","id":"t","name":"Read","input":{}}]}});

    stream.hear(&line.to_string());

    assert!(!stream.turning());
}
