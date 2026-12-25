//! What a pane asks the daemon to do, as the action API names it: an action and its arguments. A pane builds one and the shell
//! posts it; nothing here runs anything. The names are those of `ob_action::Action::name`, which obd's tests pin.

use serde_json::{Map, Value};

/// The action that approves a request the user was shown.
const REQUEST_APPROVE: &str = "request-approve";
/// The action that denies a request the user was shown.
const REQUEST_DENY: &str = "request-deny";
/// The action that types a message into a workspace's agent.
const SEND: &str = "send";
const SHIP_REQUEST: &str = "ship-request";
/// The action that decides a proposal at the revision the user was shown.
const PROPOSAL_DECIDE: &str = "proposal-decide";
/// The action that hides a workspace's local-review mark from every frontend's list.
const REVIEW_APPROVE: &str = "review-approve";

/// The action that freezes a workspace.
const ICEBOX: &str = "icebox";
/// The action that resumes a frozen workspace.
const THAW: &str = "thaw";
const RELAUNCH: &str = "relaunch";
/// The action that removes a workspace.
const RM: &str = "rm";
const RM_BACKUP: &str = "rm-backup";
/// The action that opens the workspace of a work item.
const START: &str = "start";

const SILENCE_TOGGLE: &str = "silence-toggle";

/// The action that presses a top panel button by its key.
const BUTTON_PRESS: &str = "button-press";

/// One action request: its name and arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionCall {
    /// The action's name on the wire.
    pub action: &'static str,
    /// Its arguments.
    pub args: Map<String, Value>,
}

impl ActionCall {
    fn new(action: &'static str, args: impl IntoIterator<Item = (&'static str, Value)>) -> Self {
        Self {
            action,
            args: args
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        }
    }
}

/// What a person decided about a proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Accept it.
    Approve,
    /// Refuse it.
    Deny,
    /// Ask for a change, with the note saying which.
    Change(String),
}

/// Types `text` into the agent of `workspace`: the composer's message.
#[must_use]
pub fn send_call(workspace: &str, text: &str) -> ActionCall {
    ActionCall::new(
        SEND,
        [("workspace", workspace.into()), ("text", text.into())],
    )
}

/// Asks the agent of `workspace` to ship, signed as the person's own request so it runs without asking.
#[must_use]
pub fn ship_request_call(workspace: &str) -> ActionCall {
    ActionCall::new(SHIP_REQUEST, [("workspace", workspace.into())])
}

/// Wakes the iceboxed `workspace` and types `prompt` to it when it starts.
#[must_use]
pub fn thaw_prompt_call(workspace: &str, prompt: &str) -> ActionCall {
    let mut call = thaw_call(workspace);
    call.args.insert("prompt".to_owned(), prompt.into());
    call
}

#[must_use]
pub fn silence_toggle_call(url: &str) -> ActionCall {
    ActionCall::new(SILENCE_TOGGLE, [("url", url.into())])
}

/// Hides the local-review mark of `workspace` made at `since`, the one the person reviewed.
#[must_use]
pub fn review_approve_call(workspace: &str, since: &str) -> ActionCall {
    ActionCall::new(
        REVIEW_APPROVE,
        [("workspace", workspace.into()), ("since", since.into())],
    )
}

/// Decides proposal `id` of `workspace` at revision `rev`, the one the person was shown.
#[must_use]
pub fn proposal_decide_call(workspace: &str, id: u64, rev: u64, verdict: &Verdict) -> ActionCall {
    let (word, note) = match verdict {
        Verdict::Approve => ("approve", None),
        Verdict::Deny => ("deny", None),
        Verdict::Change(note) => ("change", Some(note.as_str())),
    };
    let mut call = ActionCall::new(
        PROPOSAL_DECIDE,
        [
            ("workspace", workspace.into()),
            ("id", id.into()),
            ("rev", rev.into()),
            ("verdict", word.into()),
        ],
    );
    if let Some(text) = note {
        call.args.insert("note".to_owned(), text.into());
    }
    call
}

/// Presses the top panel button of `workspace` that has `key`: the leader chord's second key.
#[must_use]
pub fn button_press_call(workspace: &str, key: &str) -> ActionCall {
    ActionCall::new(
        BUTTON_PRESS,
        [("workspace", workspace.into()), ("key", key.into())],
    )
}

/// Starts item `id` of `repo`, as the tmux sidebar's new-workspace prompt does.
#[must_use]
pub fn start_call(repo: &str, id: &str) -> ActionCall {
    ActionCall::new(START, [("repo", repo.into()), ("id", id.into())])
}

/// Freezes `workspace`, as the tmux sidebar's `z` does.
#[must_use]
pub fn icebox_call(workspace: &str) -> ActionCall {
    ActionCall::new(ICEBOX, [("workspace", workspace.into())])
}

/// Thaws the frozen `workspace`.
#[must_use]
pub fn thaw_call(workspace: &str) -> ActionCall {
    ActionCall::new(THAW, [("workspace", workspace.into())])
}

/// Restarts the agent of `workspace` on its handoff.
#[must_use]
pub fn relaunch_call(workspace: &str) -> ActionCall {
    ActionCall::new(RELAUNCH, [("workspace", workspace.into())])
}

/// Begins the removal of `workspace` with the `kill` cause, as the tmux sidebar's confirmed `d` does.
#[must_use]
pub fn kill_call(workspace: &str) -> ActionCall {
    ActionCall::new(
        RM,
        [
            ("workspace", workspace.into()),
            ("begin", Value::Bool(true)),
            ("cause", "kill".into()),
        ],
    )
}

#[must_use]
pub fn rm_call(workspace: &str) -> ActionCall {
    ActionCall::new(RM, [("workspace", workspace.into())])
}

#[must_use]
pub fn rm_backup_call(workspace: &str, digest: &str) -> ActionCall {
    ActionCall::new(
        RM_BACKUP,
        [("workspace", workspace.into()), ("digest", digest.into())],
    )
}

/// Approves request `id` as it was shown (`digest`); `workspace` also lets the workspace run what it asks later.
#[must_use]
pub(crate) fn request_approve_call(id: &str, digest: &str, workspace: bool) -> ActionCall {
    let mut call = ActionCall::new(
        REQUEST_APPROVE,
        [("id", id.into()), ("digest", digest.into())],
    );
    if workspace {
        call.args.insert("workspace".to_owned(), Value::Bool(true));
    }
    call
}

/// Denies request `id` as it was shown (`digest`).
#[must_use]
pub(crate) fn request_deny_call(id: &str, digest: &str) -> ActionCall {
    ActionCall::new(REQUEST_DENY, [("id", id.into()), ("digest", digest.into())])
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn args(call: &ActionCall) -> Value {
        Value::Object(call.args.clone())
    }

    #[test]
    fn a_workspace_life_call_names_the_workspace() {
        let calls = [
            icebox_call("w1"),
            thaw_call("w1"),
            kill_call("w1"),
            button_press_call("w1", "r"),
            start_call("app", "ENG-1"),
        ];

        assert_eq!(
            calls.map(|call| (call.action, args(&call))),
            [
                ("icebox", json!({"workspace": "w1"})),
                ("thaw", json!({"workspace": "w1"})),
                (
                    "rm",
                    json!({"workspace": "w1", "begin": true, "cause": "kill"})
                ),
                ("button-press", json!({"workspace": "w1", "key": "r"})),
                ("start", json!({"repo": "app", "id": "ENG-1"})),
            ]
        );
    }

    #[test]
    fn each_call_names_its_action_and_arguments() {
        let send = send_call("ws1", "hello there");
        let approve = request_approve_call("abc", "d1", true);
        let deny = request_deny_call("abc", "d1");
        let change = proposal_decide_call("ws1", 3, 2, &Verdict::Change("shorter".to_owned()));
        let accept = proposal_decide_call("ws1", 3, 2, &Verdict::Approve);

        assert_eq!(
            (
                (send.action, args(&send)),
                (approve.action, args(&approve)),
                (deny.action, args(&deny)),
                (change.action, args(&change)),
                (accept.action, args(&accept)),
            ),
            (
                ("send", json!({"workspace": "ws1", "text": "hello there"})),
                (
                    "request-approve",
                    json!({"id": "abc", "digest": "d1", "workspace": true})
                ),
                ("request-deny", json!({"id": "abc", "digest": "d1"})),
                (
                    "proposal-decide",
                    json!({"workspace": "ws1", "id": 3, "rev": 2, "verdict": "change", "note": "shorter"})
                ),
                (
                    "proposal-decide",
                    json!({"workspace": "ws1", "id": 3, "rev": 2, "verdict": "approve"})
                ),
            )
        );
    }

    #[test]
    fn a_silence_toggle_is_an_action_an_agent_may_ask_for() {
        let call = silence_toggle_call("https://example.test/2");
        let action = ob_action::Action::parse(call.action).expect("the daemon has the action");

        assert_eq!(
            (
                ob_action::argv(action, &call.args).expect("accepted"),
                action.needs_human()
            ),
            (
                ["silence", "toggle", "https://example.test/2"]
                    .map(str::to_owned)
                    .to_vec(),
                false
            )
        );
    }

    #[test]
    fn a_review_calls_name_their_action_and_the_daemon_agrees_who_may_ask() {
        let calls = [
            thaw_call("ws1"),
            thaw_prompt_call("ws1", "/ship-pr"),
            review_approve_call("ws1", "2026-12-01T10:00:00Z"),
        ];

        let seen: Vec<(Value, Vec<String>, bool)> = calls
            .iter()
            .map(|call| {
                let action = ob_action::Action::parse(call.action)
                    .unwrap_or_else(|| panic!("the daemon has no action {}", call.action));
                let line = ob_action::argv(action, &call.args)
                    .unwrap_or_else(|refused| panic!("{} refused: {refused:?}", call.action));
                (args(call), line, action.needs_human())
            })
            .collect();

        assert_eq!(
            seen,
            vec![
                (
                    json!({"workspace": "ws1"}),
                    vec!["thaw".to_owned(), "ws1".to_owned()],
                    false
                ),
                (
                    json!({"workspace": "ws1", "prompt": "/ship-pr"}),
                    ["thaw", "ws1", "--prompt", "/ship-pr"]
                        .map(str::to_owned)
                        .to_vec(),
                    false
                ),
                (
                    json!({"workspace": "ws1", "since": "2026-12-01T10:00:00Z"}),
                    ["review", "approve", "ws1", "2026-12-01T10:00:00Z"]
                        .map(str::to_owned)
                        .to_vec(),
                    true
                ),
            ]
        );
    }

    /// The daemon's own table says what each call stands for, so a rename there fails here.
    #[test]
    fn the_daemon_accepts_each_call_as_a_command_and_agrees_on_who_may_ask() {
        let calls = [
            send_call("ws1", "hello"),
            request_approve_call("abc", "d1", true),
            request_deny_call("abc", "d1"),
            proposal_decide_call("ws1", 3, 2, &Verdict::Change("shorter".to_owned())),
            proposal_decide_call("ws1", 3, 2, &Verdict::Approve),
            icebox_call("w1"),
            thaw_call("w1"),
            kill_call("w1"),
            button_press_call("w1", "r"),
            start_call("app", "ENG-1"),
        ];

        let words: Vec<(Vec<String>, bool)> = calls
            .iter()
            .map(|call| {
                let action = ob_action::Action::parse(call.action)
                    .unwrap_or_else(|| panic!("the daemon has no action {}", call.action));
                let line = ob_action::argv(action, &call.args)
                    .unwrap_or_else(|refused| panic!("{} refused: {refused:?}", call.action));
                (line, action.needs_human())
            })
            .collect();

        assert_eq!(
            words,
            vec![
                (
                    vec!["send".to_owned(), "ws1".to_owned(), "hello".to_owned()],
                    false
                ),
                (
                    ["request", "approve-shown", "abc", "d1", "--workspace"]
                        .map(str::to_owned)
                        .to_vec(),
                    true
                ),
                (
                    ["request", "deny-shown", "abc", "d1"]
                        .map(str::to_owned)
                        .to_vec(),
                    true
                ),
                (
                    [
                        "propose-ui",
                        "decide",
                        "3",
                        "2",
                        "change",
                        "--note",
                        "shorter",
                        "--ws",
                        "ws1"
                    ]
                    .map(str::to_owned)
                    .to_vec(),
                    true
                ),
                (
                    ["propose-ui", "decide", "3", "2", "approve", "--ws", "ws1"]
                        .map(str::to_owned)
                        .to_vec(),
                    true
                ),
                (["icebox", "w1"].map(str::to_owned).to_vec(), false),
                (["thaw", "w1"].map(str::to_owned).to_vec(), false),
                (
                    ["rm", "w1", "--begin", "--cause", "kill"]
                        .map(str::to_owned)
                        .to_vec(),
                    false
                ),
                (
                    ["top", "press", "r", "--ws", "w1"]
                        .map(str::to_owned)
                        .to_vec(),
                    false
                ),
                (["start", "app", "ENG-1"].map(str::to_owned).to_vec(), false),
            ]
        );
    }
}
