//! A shell script stands in for `claude`: the process boundary.

use std::path::PathBuf;

use ob_chat::{PermissionMode, Verdict};
use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;

pub(crate) const GUARDED: &str = r#"{"type":"control_response","response":{"subtype":"success","request_id":"ob-settings","response":{"effective":{"hooks":{"PreToolUse":[{"matcher":"*","hooks":[{"args":["guard"]}]}]}}}}}"#;
const BARE: &str = r#"{"type":"control_response","response":{"subtype":"success","request_id":"ob-settings","response":{"effective":{}}}}"#;
const ASK: &str = r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}"#;
const RESULT: &str = r#"{"type":"result","is_error":false}"#;

pub(crate) fn fake(settings: &str) -> ChatHandle {
    let script = format!(
        r#"while IFS= read -r line; do
case "$line" in
*get_settings*) printf '%s\n' '{settings}' ;;
*'"type":"user"'*) printf '%s\n' "$line" '{ASK}' ;;
*control_response*) printf '%s\n' '{RESULT}' ;;
esac
done"#
    );
    let launch: Launch = Arc::new(move |_ws, _fresh| {
        Ok(AgentInvocation {
            cmd: ["sh", "-c", &script].map(str::to_owned).to_vec(),
            cwd: PathBuf::from("."),
            env: BTreeMap::new().into_iter().collect(),
            launch_env: Vec::new(),
        })
    });

    ChatHandle::new(launch, Arc::new(|_key| {}))
}

/// The events from `from` once `want` of them are there.
async fn heard(chat: &ChatHandle, from: usize, want: usize) -> Vec<ChatEvent> {
    loop {
        let got = chat.events("w1", from).unwrap().events;
        if got.len() >= want {
            return got;
        }
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn a_session_takes_a_message_and_streams_what_comes_of_it() {
    let chat = fake(GUARDED);
    chat.start("w1", false).await.unwrap();

    chat.command(
        "w1",
        ChatCommand::Send {
            text: "list".to_owned(),
        },
    )
    .unwrap();
    let asked = heard(&chat, 0, 2).await;
    let allow = ChatCommand::PermissionReply {
        request: "r1".to_owned(),
        verdict: Verdict::Allow,
        message: None,
    };
    chat.command("w1", allow).unwrap();

    assert_eq!(
        (asked, heard(&chat, 2, 2).await),
        (
            vec![
                ChatEvent::User {
                    text: "list".to_owned()
                },
                ChatEvent::PermissionRequest {
                    request: "r1".to_owned(),
                    tool: "Bash".to_owned(),
                    input: serde_json::json!({"command": "ls"}),
                },
            ],
            vec![
                ChatEvent::RequestClosed {
                    request: "r1".to_owned()
                },
                ChatEvent::TurnEnd { failed: false },
            ],
        )
    );
}

#[tokio::test]
async fn a_second_start_leaves_the_running_session_and_a_stop_ends_it() {
    let chat = fake(GUARDED);

    let first = chat.start("w1", false).await;
    let second = chat.start("w1", false).await;
    let stopped = chat.stop("w1").await;
    let mode = ChatCommand::SetPermissionMode {
        mode: PermissionMode::Plan,
    };

    assert_eq!(
        (
            (first.unwrap(), second.unwrap()),
            stopped,
            chat.busy(),
            chat.command("w1", mode)
        ),
        ((true, false), true, false, Err(CommandError::NoSession))
    );
}

#[rstest]
#[case::no_guard_hook(BARE)]
#[case::never_answers("not json")]
#[tokio::test]
async fn a_session_without_the_guard_hook_is_refused(#[case] settings: &str) {
    let chat = fake(settings).with_gate_wait(Duration::from_millis(200));

    let started = chat.start("w1", false).await;

    assert!(matches!(started, Err(StartError::Unguarded)));
    assert!(!chat.running("w1"));
}

#[tokio::test]
async fn a_stop_during_a_start_leaves_no_agent() {
    let chat = fake("not json");
    let starting = chat.clone();
    let started = tokio::spawn(async move { starting.start("w1", false).await });
    while !chat.running("w1") {
        tokio::task::yield_now().await;
    }

    let stopped = chat.stop("w1").await;

    assert!(matches!(started.await.unwrap(), Err(StartError::Stopped)));
    assert_eq!((stopped, chat.busy()), (true, false));
}

#[tokio::test]
async fn an_ended_session_closes_what_waited_and_a_restart_keeps_the_cursor() {
    let chat = fake(GUARDED);
    chat.start("w1", false).await.unwrap();
    let send = ChatCommand::Send {
        text: "list".to_owned(),
    };
    chat.command("w1", send).unwrap();
    heard(&chat, 0, 2).await;
    chat.stop("w1").await;
    let ended = chat.events("w1", 2).unwrap();

    chat.start("w1", false).await.unwrap();

    assert_eq!(
        (ended.events, chat.events("w1", 0).unwrap().next),
        (
            vec![ChatEvent::RequestClosed {
                request: "r1".to_owned()
            }],
            3
        )
    );
}
