//! A shell script stands in for `claude`: the process boundary.

use ob_chat::{PermissionMode, Verdict};
use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;

pub(crate) const GUARDED: &str = r#"{"type":"control_response","response":{"subtype":"success","request_id":"ob-settings","response":{"effective":{"hooks":{"PreToolUse":[{"matcher":"*","hooks":[{"args":["guard"]}]}]}}}}}"#;
const BARE: &str = r#"{"type":"control_response","response":{"subtype":"success","request_id":"ob-settings","response":{"effective":{}}}}"#;
const ASK: &str = r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}"#;
const RESULT: &str = r#"{"type":"result","is_error":false}"#;

pub(crate) fn fake(settings: &str) -> ChatHandle {
    fake_reading(settings, Path::new("/nonexistent"))
}

/// As [`fake`], its transcripts under `config`: never the developer's own.
fn fake_reading(settings: &str, config: &Path) -> ChatHandle {
    let config = config.display().to_string();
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
            env: std::iter::once(("CLAUDE_CONFIG_DIR".to_owned(), config.clone())).collect(),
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
async fn a_running_commands_last_lines_are_read_and_announced() {
    let tmp = tempfile::tempdir().unwrap();
    let uid = rustix::process::getuid().as_raw();
    let tasks = tmp.path().join(format!("claude-{uid}/-w/s1/tasks"));
    std::fs::create_dir_all(&tasks).unwrap();
    std::fs::write(tasks.join("k1.output"), "one\ntwo\n").unwrap();
    let init = r#"{"type":"system","subtype":"init","session_id":"s1","model":"m","permissionMode":"default"}"#;
    let started = r#"{"type":"system","subtype":"task_started","task_type":"local_bash","task_id":"k1","tool_use_id":"t1"}"#;
    let ended = r#"{"type":"system","subtype":"task_notification","task_id":"k1"}"#;
    let flag = tmp.path().join("end");
    let end = flag.display();
    let script = format!(
        r#"while IFS= read -r line; do
case "$line" in
*get_settings*) printf '%s\n' '{GUARDED}' ;;
*'"type":"user"'*)
  printf '%s\n' '{init}' '{started}'
  while [ ! -e '{end}' ]; do sleep 0.05; done
  printf '%s\n' '{ended}' ;;
esac
done"#
    );
    let scratch = tmp.path().display().to_string();
    let launch: Launch = Arc::new(move |_ws, _fresh| {
        Ok(AgentInvocation {
            cmd: ["sh", "-c", &script].map(str::to_owned).to_vec(),
            cwd: PathBuf::from("."),
            env: std::iter::once(("CLAUDE_CODE_TMPDIR".to_owned(), scratch.clone())).collect(),
            launch_env: Vec::new(),
        })
    });
    let (told, mut heard) = mpsc::unbounded_channel();
    let chat = ChatHandle::new(
        launch,
        Arc::new(move |key| {
            let _gone = told.send(key.to_owned());
        }),
    );
    chat.start("w1", true).await.unwrap();

    chat.command(
        "w1",
        ChatCommand::Send {
            text: "go".to_owned(),
        },
    )
    .unwrap();
    let tails = || chat.events("w1", 0).unwrap().tails;
    while tails().is_empty() {
        heard.recv().await.unwrap();
    }

    assert_eq!(
        tails(),
        BTreeMap::from([("t1".to_owned(), "one\ntwo".to_owned())])
    );

    std::fs::write(&flag, "").unwrap();
    // the ended command is announced, though it logs nothing
    tokio::time::timeout(Duration::from_secs(5), async {
        while !tails().is_empty() {
            heard.recv().await.unwrap();
        }
    })
    .await
    .unwrap();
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
        mode: None,
        message: None,
        command: None,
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
async fn a_session_is_held_while_a_prompt_waits_and_free_once_its_turn_ends() {
    let chat = fake(GUARDED);
    chat.start("w1", false).await.unwrap();
    let idle = chat.held("w1");
    let send = ChatCommand::Send {
        text: "list".to_owned(),
    };
    chat.command("w1", send).unwrap();
    let working = chat.held("w1");
    heard(&chat, 0, 2).await;
    let asked = chat.held("w1");
    let allow = ChatCommand::PermissionReply {
        request: "r1".to_owned(),
        verdict: Verdict::Allow,
        mode: None,
        message: None,
        command: None,
    };
    chat.command("w1", allow).unwrap();
    heard(&chat, 2, 2).await;

    assert_eq!(
        (idle, working.is_some(), asked, chat.held("w1")),
        (None, true, Some(Held::Prompt), None)
    );
}

#[tokio::test]
async fn a_message_queued_mid_turn_is_read_back_and_said_once_the_turn_ends() {
    let chat = fake(GUARDED);
    chat.start("w1", false).await.unwrap();
    let send = |text: &str| ChatCommand::Send {
        text: text.to_owned(),
    };
    chat.command("w1", send("one")).unwrap();
    heard(&chat, 0, 2).await;
    chat.command("w1", send("two")).unwrap();
    let queued = chat.events("w1", 0).unwrap().queued;
    let allow = ChatCommand::PermissionReply {
        request: "r1".to_owned(),
        verdict: Verdict::Allow,
        mode: None,
        message: None,
        command: None,
    };
    chat.command("w1", allow).unwrap();
    let after = heard(&chat, 2, 3).await;

    assert_eq!(
        (queued, after.get(2), chat.events("w1", 0).unwrap().queued),
        (
            vec!["two".to_owned()],
            Some(&ChatEvent::User {
                text: "two".to_owned()
            }),
            Vec::new()
        )
    );
}

#[rstest]
#[case::resumed(false, vec![ChatEvent::User { text: "earlier".to_owned() }])]
#[case::fresh(true, Vec::new())]
#[tokio::test]
async fn only_a_resumed_session_begins_with_what_was_said(
    #[case] fresh: bool,
    #[case] want: Vec<ChatEvent>,
) {
    let config = tempfile::tempdir().unwrap();
    let dir = config
        .path()
        .join("projects")
        .join(ob_fs::claude_project_folder("."));
    std::fs::create_dir_all(&dir).unwrap();
    let said = r#"{"type":"user","message":{"content":"earlier"}}"#;
    std::fs::write(dir.join("s1.jsonl"), said).unwrap();
    let chat = fake_reading(GUARDED, config.path());

    chat.start("w1", fresh).await.unwrap();

    assert_eq!(
        (chat.events("w1", 0).unwrap().events, chat.held("w1")),
        (want, None)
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

#[tokio::test]
async fn a_stop_settles_what_the_turn_owed() {
    let meta = tempfile::tempdir().unwrap();
    let chat = fake(GUARDED).with_meta(meta.path().to_path_buf());
    chat.start("w1", false).await.unwrap();

    chat.stop("w1").await;

    assert!(meta.path().join("agent/w1.settled").exists());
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

#[test]
fn a_dropped_request_that_has_closed_is_not_kept() {
    let mut kept = Vec::new();

    keep(
        &mut kept,
        ChatEvent::Question {
            request: "r1".to_owned(),
            questions: serde_json::json!([]),
        },
    );
    keep(
        &mut kept,
        ChatEvent::RequestClosed {
            request: "r1".to_owned(),
        },
    );

    assert_eq!(kept, []);
}
