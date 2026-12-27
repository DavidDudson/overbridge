//! What a pane asks the shell to post to the action API; nothing here runs anything. The names are `ob_action::Action::name`, pinned by obd's tests.

use ob_proto::gui::{BindingRow, WorkRow};
use serde_json::{Map, Value};

use ob_proto::gui::LevelMapping;

use crate::matches::GuessLine;

const REQUEST_APPROVE: &str = "request-approve";
const REQUEST_DENY: &str = "request-deny";
const SEND: &str = "send";
const SHIP_REQUEST: &str = "ship-request";
const PROPOSAL_DECIDE: &str = "proposal-decide";
const REVIEW_APPROVE: &str = "review-approve";
const REVIEW_TOGGLE: &str = "review-toggle";
const REVIEW_ASK: &str = "review-ask";
const REVIEW_SEND: &str = "review-send";
const REVIEW_DISMISS: &str = "review-dismiss";
const REVIEW_DRAFT: &str = "review-draft";
const REVIEW_SUMMARY: &str = "review-summary";

const ICEBOX: &str = "icebox";
const THAW: &str = "thaw";
const RELAUNCH: &str = "relaunch";
const RM: &str = "rm";
const RM_BACKUP: &str = "rm-backup";
const START: &str = "start";

const SILENCE_TOGGLE: &str = "silence-toggle";
const GUESS_DECIDE: &str = "guess-decide";
const BINDING_RUN: &str = "binding-run";
const LEVEL_MAPPING: &str = "level-mapping";
const CHECK_MOVE: &str = "check-move";
const CHECK_KILL: &str = "check-kill";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionCall {
    /// Wire name.
    pub action: &'static str,
    pub args: Map<String, Value>,
}

impl ActionCall {
    #[must_use]
    pub fn thread_reply(thread: &str, body: &str) -> Self {
        Self::new(
            "thread-reply",
            [("thread", Value::from(thread)), ("body", Value::from(body))],
        )
    }

    #[must_use]
    pub fn thread_resolve(thread: &str) -> Self {
        Self::new("thread-resolve", [("thread", Value::from(thread))])
    }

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Approve,
    Deny,
    Edit,
    /// The note says which change.
    Change(String),
    Rewrite(String),
}

#[must_use]
pub(crate) fn binding_run_call(
    binding: &BindingRow,
    row: &WorkRow,
    text: Option<&str>,
) -> ActionCall {
    let mut call = ActionCall::new(
        BINDING_RUN,
        [
            ("key", binding.key.as_str().into()),
            ("digest", binding.digest.as_str().into()),
            ("id", row.id.as_str().into()),
        ],
    );
    let repos = row.repos.as_deref().unwrap_or_default().join(",");
    for (name, value) in [("url", &row.url), ("repo", &row.repo), ("repos", &repos)] {
        if !value.is_empty() {
            call.args.insert(name.to_owned(), value.as_str().into());
        }
    }
    if let Some(text) = text {
        call.args.insert("text".to_owned(), text.into());
    }
    call
}

#[must_use]
pub fn check_move_call(ticket: &str, step: &str) -> ActionCall {
    ActionCall::new(CHECK_MOVE, [("id", ticket.into()), ("to", step.into())])
}

#[must_use]
pub fn check_kill_call(ticket: &str) -> ActionCall {
    ActionCall::new(CHECK_KILL, [("id", ticket.into())])
}

/// The composer's message.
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

/// Wakes an iceboxed `workspace` and types `prompt` to it when it starts.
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
/// The user's answer to a guessed blocker.
#[must_use]
pub fn guess_decide_call(guess: &GuessLine, link: bool) -> ActionCall {
    let verdict = if link { "link" } else { "not-blocked" };
    let pages = [
        ("blockedUrl", guess.blocked_url.as_str()),
        ("blockerUrl", guess.blocker_url.as_str()),
    ];
    let sent = link && pages.iter().all(|(_, url)| !url.is_empty());

    ActionCall::new(
        GUESS_DECIDE,
        [
            ("blocked", guess.blocked.as_str().into()),
            ("blocker", guess.blocker.as_str().into()),
            ("verdict", verdict.into()),
        ]
        .into_iter()
        .chain(
            pages
                .into_iter()
                .filter(|_| sent)
                .map(|(name, url)| (name, url.into())),
        ),
    )
}
/// Saves the edited level mapping.
#[must_use]
pub fn level_mapping_call(mapping: &LevelMapping) -> ActionCall {
    let mapping = serde_json::to_string(mapping).unwrap_or_default();

    ActionCall::new(LEVEL_MAPPING, [("mapping", mapping.into())])
}
/// `since` is when the mark the person reviewed was made.
#[must_use]
pub fn review_approve_call(workspace: &str, since: &str) -> ActionCall {
    ActionCall::new(
        REVIEW_APPROVE,
        [("workspace", workspace.into()), ("since", since.into())],
    )
}

#[must_use]
pub fn review_toggle_call(workspace: &str, id: &str, keep: bool, at: &str) -> ActionCall {
    ActionCall::new(
        REVIEW_TOGGLE,
        [
            ("workspace", workspace.into()),
            ("id", id.into()),
            ("keep", keep.into()),
            ("at", at.into()),
        ],
    )
}

#[must_use]
pub fn review_send_call(
    workspace: &str,
    event: &str,
    at: &str,
    force: bool,
    rev: Option<u64>,
) -> ActionCall {
    let mut call = ActionCall::new(
        REVIEW_SEND,
        [
            ("workspace", workspace.into()),
            ("event", event.into()),
            ("at", at.into()),
            ("force", force.into()),
        ],
    );
    call.args
        .extend(rev.map(|rev| ("rev".to_owned(), rev.into())));

    call
}

/// A new, edited or discarded comment of the user's own; `args` beyond `workspace` name which.
#[must_use]
pub fn review_draft_call<const N: usize>(workspace: &str, args: [(&str, Value); N]) -> ActionCall {
    let mut call = ActionCall::new(REVIEW_DRAFT, [("workspace", workspace.into())]);
    call.args
        .extend(args.map(|(name, value)| (name.to_owned(), value)));

    call
}

/// Sets the overall comment, or with no `body` asks the agent to write it.
#[must_use]
pub fn review_summary_call(workspace: &str, body: Option<&str>) -> ActionCall {
    let said = body.map_or_else(
        || ("write", Value::from(true)),
        |body| ("body", Value::from(body)),
    );

    ActionCall::new(REVIEW_SUMMARY, [("workspace", workspace.into()), said])
}

/// A question to the agent of review workspace `workspace`, with the file and line in view.
#[must_use]
pub fn review_ask_call(
    workspace: &str,
    question: &str,
    place: Option<(&str, Option<u64>)>,
) -> ActionCall {
    let mut call = ActionCall::new(
        REVIEW_ASK,
        [
            ("workspace", workspace.into()),
            ("question", question.into()),
        ],
    );
    if let Some((file, line)) = place {
        call.args.insert("file".to_owned(), file.into());
        call.args
            .extend(line.map(|line| ("line".to_owned(), line.into())));
    }
    call
}

#[must_use]
pub fn review_dismiss_call(workspace: &str) -> ActionCall {
    ActionCall::new(REVIEW_DISMISS, [("workspace", workspace.into())])
}

/// `rev` is the revision the person was shown.
#[must_use]
pub fn proposal_decide_call(workspace: &str, id: u64, rev: u64, verdict: &Verdict) -> ActionCall {
    let (word, note) = match verdict {
        Verdict::Approve => ("approve", None),
        Verdict::Deny => ("deny", None),
        Verdict::Edit => ("edit", None),
        Verdict::Change(note) => ("change", Some(note.as_str())),
        Verdict::Rewrite(body) => ("rewrite", Some(body.as_str())),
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

/// `key` is the leader chord's second key.
#[must_use]
pub fn app_call(workspace: &str, repo: &str, id: &str, start: bool) -> ActionCall {
    ActionCall::new(
        if start { "app-start" } else { "app-stop" },
        [
            ("workspace", workspace.into()),
            ("repo", repo.into()),
            ("id", id.into()),
        ],
    )
}

#[must_use]
pub fn start_call(repo: &str, id: &str) -> ActionCall {
    ActionCall::new(START, [("repo", repo.into()), ("id", id.into())])
}

#[must_use]
pub fn icebox_call(workspace: &str) -> ActionCall {
    ActionCall::new(ICEBOX, [("workspace", workspace.into())])
}

#[must_use]
pub fn thaw_call(workspace: &str) -> ActionCall {
    ActionCall::new(THAW, [("workspace", workspace.into())])
}

/// Restarts the agent on its handoff.
#[must_use]
pub fn relaunch_call(workspace: &str) -> ActionCall {
    ActionCall::new(RELAUNCH, [("workspace", workspace.into())])
}

/// Removes with the `kill` cause.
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
pub fn cleanup_call(workspace: &str) -> ActionCall {
    ActionCall::new(
        RM,
        [
            ("workspace", workspace.into()),
            ("begin", true.into()),
            ("cause", "cleanup".into()),
        ],
    )
}

#[must_use]
pub fn rm_backup_call(workspace: &str, digest: &str) -> ActionCall {
    ActionCall::new(
        RM_BACKUP,
        [("workspace", workspace.into()), ("digest", digest.into())],
    )
}
/// `digest` is the request as shown; `workspace` also lets the workspace run what it asks later.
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

/// `digest` is the request as shown.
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
            app_call("w1", "api", "web", false),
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
                (
                    "app-stop",
                    json!({"workspace": "w1", "repo": "api", "id": "web"})
                ),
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
    fn a_guess_answer_is_a_command_the_daemon_runs() {
        let guess = GuessLine {
            blocked: "app#1".to_owned(),
            blocker: "app#2".to_owned(),
            quote: "after #2".to_owned(),
            blocked_url: "u/1".to_owned(),
            blocker_url: "u/2".to_owned(),
        };
        let line = |link| {
            let call = guess_decide_call(&guess, link);
            let action = ob_action::Action::parse(call.action).expect("the daemon has the action");

            ob_action::argv(action, &call.args).expect("accepted")
        };

        assert_eq!(
            line(true),
            ["worklist", "guess", "app#1", "app#2", "link", "u/1", "u/2"]
        );
        assert_eq!(
            line(false),
            ["worklist", "guess", "app#1", "app#2", "not-blocked"]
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

    /// Checked against the daemon's own table, so a rename there fails here.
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
            app_call("w1", "api", "web", true),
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
                    ["app", "web", "start", "--ws", "w1", "--repo", "api"]
                        .map(str::to_owned)
                        .to_vec(),
                    false
                ),
                (["start", "app", "ENG-1"].map(str::to_owned).to_vec(), false),
            ]
        );
    }
}
