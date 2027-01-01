//! What a pane asks the shell to post to the action API; nothing here runs anything.

use ob_action::Action;
use ob_proto::gui::{BindingRow, PrRow, WorkRow};
use serde_json::{Map, Value};

use ob_proto::gui::LevelMapping;

use crate::matches::GuessLine;

/// The listed row a config key acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Subject {
    pub(crate) id: String,
    url: String,
    repo: String,
    repos: String,
}

impl From<&WorkRow> for Subject {
    fn from(row: &WorkRow) -> Self {
        Self {
            id: row.id.clone(),
            url: row.url.clone(),
            repo: row.repo.clone(),
            repos: row.repos.as_deref().unwrap_or_default().join(","),
        }
    }
}

/// A PR's id starts with `#`, which no ticket's does, and its `repos` carries the head branch.
impl From<&PrRow> for Subject {
    fn from(row: &PrRow) -> Self {
        Self {
            id: format!("#{}", row.number),
            url: row.url.clone(),
            repo: row.repo.clone(),
            repos: row.branch.clone().unwrap_or_default(),
        }
    }
}

/// The lines a new pending review comment covers.
#[derive(Debug, Clone, Copy)]
pub struct PendingLines<'a> {
    pub file: &'a str,
    pub line: u64,
    pub start: Option<u64>,
    pub start_left: bool,
    pub left: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionCall {
    pub action: Action,
    pub args: Map<String, Value>,
}

impl ActionCall {
    /// `changes` is the batch `settings-save` takes: each a key, with no value for a reset.
    #[must_use]
    pub fn settings_save(changes: &Value) -> Self {
        Self::new(
            Action::SettingsSave,
            [("changes", Value::from(changes.to_string()))],
        )
    }

    #[must_use]
    pub fn repo_add(name: &str, url: &str) -> Self {
        Self::new(
            Action::RepoAdd,
            [("name", Value::from(name)), ("url", Value::from(url))],
        )
    }

    #[must_use]
    pub fn thread_reply(thread: &str, body: &str) -> Self {
        Self::new(
            Action::ThreadReply,
            [("thread", Value::from(thread)), ("body", Value::from(body))],
        )
    }

    #[must_use]
    pub fn check_again(ws: &str, command: &str) -> Self {
        Self::new(
            Action::CheckAgain,
            [("ws", Value::from(ws)), ("command", Value::from(command))],
        )
    }

    #[must_use]
    pub fn thread_resolve(thread: &str) -> Self {
        Self::new(Action::ThreadResolve, [("thread", Value::from(thread))])
    }

    #[must_use]
    pub fn pending_add(
        repo: &str,
        number: u64,
        head: Option<&str>,
        lines: &PendingLines<'_>,
        body: &str,
    ) -> Self {
        let mut args = vec![
            ("file", Value::from(lines.file)),
            ("line", Value::from(lines.line)),
            ("left", Value::from(lines.left)),
            ("body", Value::from(body)),
        ];
        args.extend(lines.start.map(|start| ("start", Value::from(start))));
        args.extend(
            lines
                .start
                .map(|_| ("startLeft", Value::from(lines.start_left))),
        );
        args.extend(head.map(|head| ("head", Value::from(head))));
        Self::pending(repo, number, args)
    }

    #[must_use]
    pub fn pending_edit(repo: &str, number: u64, id: &str, body: &str) -> Self {
        let args = vec![("id", Value::from(id)), ("body", Value::from(body))];
        Self::pending(repo, number, args)
    }

    #[must_use]
    pub fn pending_discard(repo: &str, number: u64, id: &str) -> Self {
        let args = vec![("id", Value::from(id)), ("discard", Value::from(true))];
        Self::pending(repo, number, args)
    }

    #[must_use]
    pub fn pending_submit(repo: &str, number: u64, event: &str, body: &str) -> Self {
        Self::new(
            Action::PendingSubmit,
            [
                ("repo", Value::from(repo)),
                ("number", Value::from(number)),
                ("event", Value::from(event)),
                ("body", Value::from(body)),
            ],
        )
    }

    fn pending(repo: &str, number: u64, rest: Vec<(&'static str, Value)>) -> Self {
        let pull = [("repo", Value::from(repo)), ("number", Value::from(number))];
        Self::new(Action::PendingComment, pull.into_iter().chain(rest))
    }

    fn new(action: Action, args: impl IntoIterator<Item = (&'static str, Value)>) -> Self {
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

/// A window chord acts on the focused workspace, if any.
pub(crate) fn window_run_call(binding: &BindingRow, ws: Option<&str>) -> ActionCall {
    let mut call = ActionCall::new(
        Action::BindingRun,
        [
            ("key", binding.key.as_str().into()),
            ("digest", binding.digest.as_str().into()),
        ],
    );
    if let Some(ws) = ws {
        call.args.insert("ws".to_owned(), ws.into());
    }

    call
}

#[must_use]
pub(crate) fn binding_run_call(
    binding: &BindingRow,
    row: &Subject,
    text: Option<&str>,
) -> ActionCall {
    let mut call = ActionCall::new(
        Action::BindingRun,
        [
            ("key", binding.key.as_str().into()),
            ("digest", binding.digest.as_str().into()),
            ("id", row.id.as_str().into()),
        ],
    );
    for (name, value) in [
        ("url", &row.url),
        ("repo", &row.repo),
        ("repos", &row.repos),
    ] {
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
    ActionCall::new(
        Action::CheckMove,
        [("id", ticket.into()), ("to", step.into())],
    )
}

#[must_use]
pub fn check_kill_call(ticket: &str) -> ActionCall {
    ActionCall::new(Action::CheckKill, [("id", ticket.into())])
}

/// `pause` false resumes.
#[must_use]
pub fn armada_pause_call(name: &str, pause: bool) -> ActionCall {
    let action = if pause {
        Action::ArmadaPause
    } else {
        Action::ArmadaResume
    };

    ActionCall::new(action, [("name", name.into())])
}

/// `workspaces` removes the armada's workspaces too. `created` is the armada the person confirmed.
#[must_use]
pub fn armada_rm_call(name: &str, workspaces: bool, created: u64) -> ActionCall {
    ActionCall::new(
        Action::ArmadaRm,
        [
            ("name", name.into()),
            ("workspaces", workspaces.into()),
            ("created", created.to_string().into()),
        ],
    )
}

#[must_use]
pub fn armada_retry_call(name: &str, item: &str) -> ActionCall {
    ActionCall::new(
        Action::ArmadaRetry,
        [("name", name.into()), ("item", item.into())],
    )
}

/// `item` none clears the focus.
#[must_use]
pub(crate) fn armada_focus_call(name: &str, item: Option<&str>) -> ActionCall {
    let args = std::iter::once(("name", name.into())).chain(item.map(|key| ("item", key.into())));

    ActionCall::new(Action::ArmadaFocus, args)
}

#[must_use]
pub(crate) fn armada_priority_call(name: &str, priority: u32) -> ActionCall {
    ActionCall::new(
        Action::ArmadaPriority,
        [
            ("name", name.into()),
            ("priority", priority.to_string().into()),
        ],
    )
}

/// `call`, a send or a thaw, carrying the review comments in its text so they are stored as findings.
#[must_use]
pub fn with_notes(mut call: ActionCall, notes: Option<&str>) -> ActionCall {
    // notes that would get the whole request refused are left out: the comments still reach the agent
    let typed: usize = call
        .args
        .values()
        .filter_map(Value::as_str)
        .map(str::len)
        .sum();
    let fits = |notes: &&str| {
        notes.len() <= ob_action::BODY_MAX / 2
            && typed.saturating_add(notes.len()) <= ob_action::BODY_MAX / 4 * 3
    };
    call.args.extend(
        notes
            .filter(fits)
            .map(|notes| ("notes".to_owned(), notes.into())),
    );
    call
}

/// The composer's message.
#[must_use]
pub fn send_call(workspace: &str, text: &str) -> ActionCall {
    ActionCall::new(
        Action::Send,
        [("workspace", workspace.into()), ("text", text.into())],
    )
}

/// Registers a claude.ai artifact link the person pasted with `workspace`.
#[must_use]
pub fn artifact_link_call(workspace: &str, url: &str) -> ActionCall {
    ActionCall::new(
        Action::ArtifactLink,
        [("workspace", workspace.into()), ("url", url.into())],
    )
}

/// Asks the agent of `workspace` to ship, signed as the person's own request so it runs without asking.
#[must_use]
pub fn ship_request_call(workspace: &str) -> ActionCall {
    ActionCall::new(Action::ShipRequest, [("workspace", workspace.into())])
}

/// Sends again the inbox message `id` that delivery gave up on: a person's decision.
#[must_use]
pub fn inbox_retry_call(workspace: &str, id: &str) -> ActionCall {
    ActionCall::new(
        Action::InboxRetry,
        [("workspace", workspace.into()), ("id", id.into())],
    )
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
    ActionCall::new(Action::SilenceToggle, [("url", url.into())])
}
/// Silences the item, whatever it was.
#[must_use]
pub fn silence_on_call(url: &str) -> ActionCall {
    ActionCall::new(
        Action::SilenceToggle,
        [("url", url.into()), ("on", true.into())],
    )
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
        Action::GuessDecide,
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

    ActionCall::new(Action::LevelMapping, [("mapping", mapping.into())])
}
/// `since` is when the mark the person reviewed was made.
#[must_use]
pub fn review_approve_call(workspace: &str, since: &str) -> ActionCall {
    ActionCall::new(
        Action::ReviewApprove,
        [("workspace", workspace.into()), ("since", since.into())],
    )
}

#[must_use]
pub fn review_toggle_call(workspace: &str, id: &str, keep: bool, at: &str) -> ActionCall {
    ActionCall::new(
        Action::ReviewToggle,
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
        Action::ReviewSend,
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
    let mut call = ActionCall::new(Action::ReviewDraft, [("workspace", workspace.into())]);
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

    ActionCall::new(
        Action::ReviewSummary,
        [("workspace", workspace.into()), said],
    )
}

/// A question to the agent of review workspace `workspace`, with the file and line in view.
#[must_use]
pub fn review_ask_call(
    workspace: &str,
    question: &str,
    place: Option<(&str, Option<u64>)>,
) -> ActionCall {
    let mut call = ActionCall::new(
        Action::ReviewAsk,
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
pub fn finding_decide_call(workspace: &str, id: &str, outcome: &str) -> ActionCall {
    ActionCall::new(
        Action::FindingDecide,
        [
            ("workspace", workspace.into()),
            ("id", id.into()),
            ("outcome", outcome.into()),
        ],
    )
}

#[must_use]
pub fn review_dismiss_call(workspace: &str) -> ActionCall {
    ActionCall::new(Action::ReviewDismiss, [("workspace", workspace.into())])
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
        Action::ProposalDecide,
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
        if start {
            Action::AppStart
        } else {
            Action::AppStop
        },
        [
            ("workspace", workspace.into()),
            ("repo", repo.into()),
            ("id", id.into()),
        ],
    )
}

#[must_use]
pub fn start_call(repo: &str, id: &str) -> ActionCall {
    ActionCall::new(Action::Start, [("repo", repo.into()), ("id", id.into())])
}

/// What the fields of a work item to start come to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemStart {
    Run(ActionCall),
    AskRepo,
    NoId,
    /// The server's own reason for not taking a field.
    Refused(String),
}

/// An empty `repo` takes the one repo in `held`. An empty `prompt` leaves the agent its item loop.
#[must_use]
pub fn item_start(id: &str, repo: &str, prompt: &str, held: &[String]) -> ItemStart {
    let repo = match (repo, held) {
        ("", [only]) => only.as_str(),
        (named, _) => named,
    };
    if id.is_empty() {
        return ItemStart::NoId;
    }

    if repo.is_empty() {
        return ItemStart::AskRepo;
    }

    let prompt = (!prompt.is_empty()).then(|| ("prompt", prompt.into()));

    let call = ActionCall::new(
        Action::Start,
        [("repo", repo.into()), ("id", id.into())]
            .into_iter()
            .chain(prompt),
    );

    match ob_action::argv(call.action, &call.args) {
        Ok(_) => ItemStart::Run(call),
        Err(refusal) => ItemStart::Refused(refusal.error),
    }
}

/// `items` are `<repo>#<id>`.
#[must_use]
pub(crate) fn loop_start_call(items: &[String], at_once: u32) -> ActionCall {
    ActionCall::new(
        Action::LoopStart,
        [
            ("items", Value::from(items.to_vec())),
            ("atOnce", at_once.into()),
        ],
    )
}

#[must_use]
pub(crate) fn loop_stop_call() -> ActionCall {
    ActionCall::new(Action::LoopStop, [])
}

/// An empty `repo` makes the workspace with none.
#[must_use]
pub fn new_call(name: &str, repo: &str) -> ActionCall {
    let repo = (!repo.is_empty()).then(|| ("repo", repo.into()));

    ActionCall::new(
        Action::New,
        std::iter::once(("name", name.into())).chain(repo),
    )
}

#[must_use]
pub fn icebox_call(workspace: &str) -> ActionCall {
    ActionCall::new(Action::Icebox, [("workspace", workspace.into())])
}

#[must_use]
pub fn thaw_call(workspace: &str) -> ActionCall {
    ActionCall::new(Action::Thaw, [("workspace", workspace.into())])
}

/// Holds `workspace` until `on` lets it go: a PR when it holds `#` or `://`, else a workspace.
#[must_use]
pub fn block_call(workspace: &str, on: &str) -> ActionCall {
    let key = if on.contains('#') || on.contains("://") {
        "onPr"
    } else {
        "on"
    };

    ActionCall::new(
        Action::Block,
        [("workspace", workspace.into()), (key, on.into())],
    )
}

#[must_use]
pub fn add_repo_call(workspace: &str, repo: &str) -> ActionCall {
    ActionCall::new(
        Action::Add,
        [("workspace", workspace.into()), ("repo", repo.into())],
    )
}

#[must_use]
pub fn fix_main_call(repo: &str) -> ActionCall {
    ActionCall::new(Action::FixMain, [("repo", repo.into())])
}

#[must_use]
pub fn finished_restart_call(workspace: &str, at: u64) -> ActionCall {
    ActionCall::new(
        Action::FinishedRestart,
        [
            ("workspace", workspace.into()),
            ("at", at.to_string().into()),
        ],
    )
}

#[must_use]
pub fn agent_stop_call(workspace: &str) -> ActionCall {
    ActionCall::new(Action::AgentStop, [("workspace", workspace.into())])
}

/// An empty `name` takes the command's default; `repos` are space separated.
#[must_use]
pub fn admin_start_call(name: &str, repos: &str) -> ActionCall {
    let name = (!name.is_empty()).then(|| ("name", name.into()));
    let repos: Vec<&str> = repos.split_whitespace().collect();
    let repos = (!repos.is_empty()).then(|| ("repos", repos.into()));

    ActionCall::new(Action::AdminStart, name.into_iter().chain(repos))
}

#[must_use]
pub fn local_review_clear_call(workspace: &str, since: &str) -> ActionCall {
    ActionCall::new(
        Action::LocalReviewClear,
        [("workspace", workspace.into()), ("since", since.into())],
    )
}

/// Restarts the agent on its handoff.
#[must_use]
pub fn relaunch_call(workspace: &str) -> ActionCall {
    ActionCall::new(Action::Relaunch, [("workspace", workspace.into())])
}

/// Removes with the `kill` cause.
#[must_use]
pub fn kill_call(workspace: &str) -> ActionCall {
    ActionCall::new(
        Action::Rm,
        [
            ("workspace", workspace.into()),
            ("begin", Value::Bool(true)),
            ("cause", "kill".into()),
        ],
    )
}

#[must_use]
pub fn rm_call(workspace: &str) -> ActionCall {
    ActionCall::new(Action::Rm, [("workspace", workspace.into())])
}

/// Set one agent-risk setting of `workspace`, or reset it with no `value`.
#[must_use]
pub fn override_call(workspace: &str, key: &str, value: Option<&str>) -> ActionCall {
    ActionCall::new(
        Action::Override,
        [("workspace", workspace.into()), ("key", key.into())]
            .into_iter()
            .chain(value.map(|value| ("value", value.into()))),
    )
}

#[must_use]
pub fn cleanup_call(workspace: &str) -> ActionCall {
    ActionCall::new(
        Action::Rm,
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
        Action::RmBackup,
        [("workspace", workspace.into()), ("digest", digest.into())],
    )
}
/// `digest` is the request as shown; `workspace` also lets the workspace run what it asks later.
#[must_use]
pub(crate) fn request_approve_call(id: &str, digest: &str, workspace: bool) -> ActionCall {
    let mut call = ActionCall::new(
        Action::RequestApprove,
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
    ActionCall::new(
        Action::RequestDeny,
        [("id", id.into()), ("digest", digest.into())],
    )
}

/// Stops a handed command that is running.
pub(crate) fn request_stop_call(id: &str, digest: &str) -> ActionCall {
    ActionCall::new(
        Action::RequestStop,
        [("id", id.into()), ("digest", digest.into())],
    )
}

pub(crate) fn proposal_call(action: Action, id: &str, digest: &str) -> ActionCall {
    ActionCall::new(action, [("id", id.into()), ("digest", digest.into())])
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
    fn a_work_item_starts_in_the_named_or_only_held_repo() {
        let run = |args: Value| {
            ItemStart::Run(ActionCall {
                action: Action::Start,
                args: args.as_object().expect("an object").clone(),
            })
        };
        let one: &[&str] = &["app"];
        let two: &[&str] = &["app", "web"];

        for (id, repo, prompt, held, want) in [
            ("7", "", "", one, run(json!({"repo": "app", "id": "7"}))),
            ("7", "web", "", one, run(json!({"repo": "web", "id": "7"}))),
            (
                "7",
                "web",
                "fix the test",
                two,
                run(json!({"repo": "web", "id": "7", "prompt": "fix the test"})),
            ),
            ("7", "", "", two, ItemStart::AskRepo),
            ("7", "", "", &[], ItemStart::AskRepo),
            ("", "app", "", one, ItemStart::NoId),
            (
                "7",
                "",
                "- fix it",
                one,
                ItemStart::Refused(
                    "args.prompt must be non-empty text that does not start with a dash".to_owned(),
                ),
            ),
            (
                "ENG 7",
                "",
                "",
                one,
                ItemStart::Refused("args.id must be a plain word".to_owned()),
            ),
        ] {
            let held: Vec<String> = held.iter().map(|name| (*name).to_owned()).collect();

            assert_eq!(
                item_start(id, repo, prompt, &held),
                want,
                "{id} {repo} {held:?}"
            );
        }
    }

    #[test]
    fn a_workspace_decision_call_is_one_the_daemon_takes_from_a_person() {
        let calls = [
            block_call("w1", "w2"),
            block_call("w1", "acme/app#12"),
            block_call("w1", "https://github.com/acme/app/pull/12"),
            add_repo_call("w1", "web"),
            admin_start_call("", ""),
            admin_start_call("ops", " api  web "),
            local_review_clear_call("w1", "2026-12-01T10:00:00Z"),
        ];

        let lines: Vec<_> = calls
            .iter()
            .map(|call| ob_action::argv(call.action, &call.args).map(|line| line.join(" ")))
            .collect::<Result<_, _>>()
            .expect("argv");

        assert!(calls.iter().all(|call| call.action.needs_human()));
        assert_eq!(
            lines,
            [
                "block w1 --on w2",
                "block w1 --on-pr acme/app#12",
                "block w1 --on-pr https://github.com/acme/app/pull/12",
                "add web --ws w1",
                "admin start",
                "admin start ops -r api -r web",
                "local-review clear --ws w1 --since 2026-12-01T10:00:00Z",
            ]
        );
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
                (Action::Icebox, json!({"workspace": "w1"})),
                (Action::Thaw, json!({"workspace": "w1"})),
                (
                    Action::Rm,
                    json!({"workspace": "w1", "begin": true, "cause": "kill"})
                ),
                (
                    Action::AppStop,
                    json!({"workspace": "w1", "repo": "api", "id": "web"})
                ),
                (Action::Start, json!({"repo": "app", "id": "ENG-1"})),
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
                (
                    Action::Send,
                    json!({"workspace": "ws1", "text": "hello there"})
                ),
                (
                    Action::RequestApprove,
                    json!({"id": "abc", "digest": "d1", "workspace": true})
                ),
                (Action::RequestDeny, json!({"id": "abc", "digest": "d1"})),
                (
                    Action::ProposalDecide,
                    json!({"workspace": "ws1", "id": 3, "rev": 2, "verdict": "change", "note": "shorter"})
                ),
                (
                    Action::ProposalDecide,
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
            let action = call.action;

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
        let action = call.action;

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
                let action = call.action;
                let line = ob_action::argv(action, &call.args)
                    .unwrap_or_else(|refused| panic!("{:?} refused: {refused:?}", call.action));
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
            loop_start_call(&["app#1".to_owned()], 2),
            loop_stop_call(),
        ];

        let words: Vec<(Vec<String>, bool)> = calls
            .iter()
            .map(|call| {
                let action = call.action;
                let line = ob_action::argv(action, &call.args)
                    .unwrap_or_else(|refused| panic!("{:?} refused: {refused:?}", call.action));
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
                (
                    ["armada", "loop", "app#1", "--at-once", "2"]
                        .map(str::to_owned)
                        .to_vec(),
                    true
                ),
                (
                    ["armada", "pause", "loop"].map(str::to_owned).to_vec(),
                    true
                ),
            ]
        );
    }
}
