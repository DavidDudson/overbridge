//! The wire types, the refusal rules and the command line each action stands for.

use std::collections::BTreeMap;

use ob_ids::RepoSlug;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{BODY_MAX, SCHEMA_VERSION};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Start,
    /// An empty workspace under a name the person typed.
    New,
    Rm,
    /// Pushes local-only work to backup branches, then removes.
    RmBackup,
    Icebox,
    Thaw,
    /// Restarts on the handoff, resuming the session.
    Relaunch,
    Send,
    /// Registers a claude.ai artifact link with a workspace.
    ArtifactLink,
    /// Puts a signed ship request in a workspace's inbox; its agent runs it without asking (a human decision). obd does it itself: no command does.
    ShipRequest,
    /// Sends again an inbox message delivery gave up on (a human decision). obd does it itself: no command does.
    InboxRetry,
    /// A human decision, on a pending request the user was shown.
    RequestApprove,
    /// A human decision, on a pending request the user was shown.
    RequestDeny,
    /// A human decision: stops a running command handed to the user.
    RequestStop,
    /// A human decision: writes the root config change a person was shown.
    ProposalApply,
    /// A human decision: rejects the root config change a person was shown.
    ProposalReject,
    AppStart,
    AppStop,
    AppRestart,
    /// The `run` of a button, by its id in the repo config. A human decision: a button may deploy.
    ButtonRun,
    BindingRun,
    ThreadReply,
    ThreadResolve,
    PendingComment,
    PendingSubmit,
    /// The user marking a review finding actioned or dismissing it.
    FindingDecide,
    /// Register a repo and clone it. A human decision: a frontend only; an agent runs `repo add` itself.
    RepoAdd,
    /// Save a batch of changes to the app settings. A human decision.
    SettingsSave,
    /// Set or reset one agent-risk setting of a workspace. A human decision.
    Override,
    WatchToggle,
    PrReady,
    PrDraft,
    /// At the head commit the person was shown (a human decision).
    PrMerge,
    PrUpdate,
    PrRerun,
    PrAuto,
    PrNoAuto,
    WatchWake,
    /// At the revision the person was shown (a human decision).
    ProposalDecide,
    /// Reruns one failed check of a PR, within the flake budget.
    CiRerun,
    LayoutChoose,
    LayoutPane,
    /// Model or effort; takes effect from the next turn.
    Model,
    DiffPatch,
    /// Hides the mark from every frontend's review list until it is marked again (a human decision).
    ReviewApprove,
    ReviewToggle,
    ReviewSend,
    ReviewDismiss,
    /// A question to the review workspace's agent about the change under review.
    ReviewAsk,
    /// Adds, edits or discards one of the user's own review comments.
    ReviewDraft,
    /// Sets the review's overall comment, or asks the agent to write it.
    ReviewSummary,
    /// Records the rows a pane needs, then fits every panel height.
    FitHeights,
    /// Brings every tab's widths back to the layout.
    FitWidths,
    DiffPanelClose,
    DiffPanelTouch,
    /// The sidebar's next-tab key: the next tab that needs the user.
    Next,
    SilenceToggle,
    CheckMove,
    CheckKill,
    /// Runs an `overbridge check` command a session ran, once more (a human decision).
    CheckAgain,
    GuessDecide,
    LevelMapping,
    /// Stops an armada starting or thawing items (a human decision).
    ArmadaPause,
    /// A human decision.
    ArmadaResume,
    /// Tries a stalled armada item again (a human decision).
    ArmadaRetry,
    /// Sets or clears the item an armada finishes first (a human decision).
    ArmadaFocus,
    /// Sets how far ahead an armada goes (a human decision).
    ArmadaPriority,
    /// Removes an armada, with `workspaces` its workspaces too (a human decision).
    ArmadaRm,
    /// Starts the loop over the items the person picked (a human decision: it starts agents unattended).
    LoopStart,
    /// The loop starts no more (a human decision).
    LoopStop,
    /// Holds a workspace until another workspace or a PR lets it go (a human decision).
    Block,
    /// Adds a repo to a workspace (a human decision).
    Add,
    /// Starts an admin workspace (a human decision).
    AdminStart,
    /// Drops a local-review mark (a human decision).
    LocalReviewClear,
    /// Starts the one agent that fixes a repo's red default branch (a human decision).
    FixMain,
    /// Stops a workspace's agent and keeps the workspace (a human decision).
    AgentStop,
    /// Starts a finished workspace again under its name (a human decision).
    FinishedRestart,
}

/// `parse` looks for a name in this order.
const ALL: [Action; 77] = [
    Action::Start,
    Action::New,
    Action::Rm,
    Action::RmBackup,
    Action::Icebox,
    Action::Thaw,
    Action::Relaunch,
    Action::Send,
    Action::ArtifactLink,
    Action::ShipRequest,
    Action::InboxRetry,
    Action::RequestApprove,
    Action::RequestDeny,
    Action::RequestStop,
    Action::ProposalApply,
    Action::ProposalReject,
    Action::AppStart,
    Action::AppStop,
    Action::AppRestart,
    Action::ButtonRun,
    Action::BindingRun,
    Action::ThreadReply,
    Action::ThreadResolve,
    Action::PendingComment,
    Action::PendingSubmit,
    Action::FindingDecide,
    Action::SettingsSave,
    Action::Override,
    Action::RepoAdd,
    Action::WatchToggle,
    Action::PrReady,
    Action::PrDraft,
    Action::PrMerge,
    Action::PrUpdate,
    Action::PrRerun,
    Action::PrAuto,
    Action::PrNoAuto,
    Action::WatchWake,
    Action::ProposalDecide,
    Action::CiRerun,
    Action::LayoutChoose,
    Action::LayoutPane,
    Action::Model,
    Action::DiffPatch,
    Action::ReviewApprove,
    Action::ReviewToggle,
    Action::ReviewSend,
    Action::ReviewDismiss,
    Action::ReviewAsk,
    Action::ReviewDraft,
    Action::ReviewSummary,
    Action::FitHeights,
    Action::FitWidths,
    Action::DiffPanelClose,
    Action::DiffPanelTouch,
    Action::Next,
    Action::SilenceToggle,
    Action::CheckMove,
    Action::CheckKill,
    Action::CheckAgain,
    Action::GuessDecide,
    Action::LevelMapping,
    Action::ArmadaPause,
    Action::ArmadaResume,
    Action::ArmadaRetry,
    Action::ArmadaFocus,
    Action::ArmadaPriority,
    Action::ArmadaRm,
    Action::LoopStart,
    Action::LoopStop,
    Action::Block,
    Action::Add,
    Action::AdminStart,
    Action::LocalReviewClear,
    Action::FixMain,
    Action::AgentStop,
    Action::FinishedRestart,
];

impl Action {
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        ALL.into_iter().find(|action| action.name() == name)
    }

    /// Also the command it runs.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::New => "new",
            Self::Rm => "rm",
            Self::RmBackup => "rm-backup",
            Self::Icebox => "icebox",
            Self::Thaw => "thaw",
            Self::Relaunch => "relaunch",
            Self::Send => "send",
            Self::ArtifactLink => "artifact-link",
            Self::ShipRequest => "ship-request",
            Self::InboxRetry => "inbox-retry",
            Self::RequestApprove => "request-approve",
            Self::RequestDeny => "request-deny",
            Self::RequestStop => "request-stop",
            Self::ProposalApply => "proposal-apply",
            Self::ProposalReject => "proposal-reject",
            Self::AppStart => "app-start",
            Self::AppStop => "app-stop",
            Self::AppRestart => "app-restart",
            Self::ButtonRun => "button-run",
            Self::BindingRun => "binding-run",
            Self::ThreadReply => "thread-reply",
            Self::ThreadResolve => "thread-resolve",
            Self::PendingComment => "pending-comment",
            Self::PendingSubmit => "pending-submit",
            Self::FindingDecide => "finding-decide",
            Self::SettingsSave => "settings-save",
            Self::Override => "override",
            Self::RepoAdd => "repo-add",
            Self::WatchToggle => "watch-toggle",
            Self::PrReady => "pr-ready",
            Self::PrDraft => "pr-draft",
            Self::PrMerge => "pr-merge",
            Self::PrUpdate => "pr-update",
            Self::PrRerun => "pr-rerun",
            Self::PrAuto => "pr-auto",
            Self::PrNoAuto => "pr-no-auto",
            Self::WatchWake => "watch-wake",
            Self::ProposalDecide => "proposal-decide",
            Self::CiRerun => "ci-rerun",
            Self::LayoutChoose => "layout-choose",
            Self::LayoutPane => "layout-pane",
            Self::Model => "model",
            Self::DiffPatch => "diff-patch",
            Self::ReviewApprove => "review-approve",
            Self::ReviewToggle => "review-toggle",
            Self::ReviewSend => "review-send",
            Self::ReviewDismiss => "review-dismiss",
            Self::ReviewAsk => "review-ask",
            Self::ReviewDraft => "review-draft",
            Self::ReviewSummary => "review-summary",
            Self::FitHeights => "fit-heights",
            Self::FitWidths => "fit-widths",
            Self::DiffPanelClose => "diff-panel-close",
            Self::DiffPanelTouch => "diff-panel-touch",
            Self::Next => "next",
            Self::SilenceToggle => "silence-toggle",
            Self::CheckMove => "check-move",
            Self::CheckKill => "check-kill",
            Self::CheckAgain => "check-again",
            Self::GuessDecide => "guess-decide",
            Self::LevelMapping => "level-mapping",
            Self::ArmadaPause => "armada-pause",
            Self::ArmadaResume => "armada-resume",
            Self::ArmadaRetry => "armada-retry",
            Self::ArmadaFocus => "armada-focus",
            Self::ArmadaPriority => "armada-priority",
            Self::ArmadaRm => "armada-rm",
            Self::LoopStart => "loop-start",
            Self::LoopStop => "loop-stop",
            Self::Block => "block",
            Self::Add => "add",
            Self::AdminStart => "admin-start",
            Self::FixMain => "fix-main",
            Self::AgentStop => "agent-stop",
            Self::FinishedRestart => "finished-restart",
            Self::LocalReviewClear => "local-review-clear",
        }
    }

    /// The request must carry the human token, which no agent holds.
    #[must_use]
    pub const fn needs_human(self) -> bool {
        matches!(
            self,
            Self::ShipRequest
                | Self::InboxRetry
                | Self::RequestApprove
                | Self::RequestDeny
                | Self::RequestStop
                | Self::ProposalApply
                | Self::ProposalReject
                | Self::PrMerge
                | Self::PrAuto
                | Self::ButtonRun
                | Self::BindingRun
                | Self::ThreadReply
                | Self::ThreadResolve
                | Self::PendingComment
                | Self::PendingSubmit
                | Self::FindingDecide
                | Self::SettingsSave
                | Self::Override
                | Self::RepoAdd
                | Self::ProposalDecide
                | Self::GuessDecide
                | Self::ReviewApprove
                | Self::CheckMove
                | Self::CheckKill
                | Self::CheckAgain
                | Self::ReviewToggle
                | Self::ReviewSend
                | Self::ReviewDismiss
                | Self::ReviewAsk
                | Self::ReviewDraft
                | Self::ReviewSummary
                | Self::ArmadaPause
                | Self::ArmadaResume
                | Self::ArmadaRetry
                | Self::ArmadaFocus
                | Self::ArmadaPriority
                | Self::ArmadaRm
                | Self::LoopStart
                | Self::LoopStop
                | Self::Block
                | Self::Add
                | Self::AdminStart
                | Self::LocalReviewClear
                | Self::FixMain
                | Self::AgentStop
                | Self::FinishedRestart
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub version: u32,
    pub action: String,
    #[serde(default)]
    pub args: Map<String, Value>,
    pub idempotency_key: String,
    pub client_id: String,
    /// Read by a person's frontend from the daemon's folder; checked for [`Action::needs_human`] actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human_token: Option<String>,
    /// The command runs here, so it sees the workspace the caller is bound to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Only [`CARRIED_ENV`] names: the command runs as the caller's workspace.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

pub const CARRIED_ENV: [&str; 2] = ["OVERBRIDGE_NAME", "OVERBRIDGE_TAB"];

fn plain_text(text: &str, limit: usize) -> bool {
    !text.is_empty() && text.len() <= limit && !text.chars().any(char::is_control)
}

fn refuse_scene(request: &Request) -> Result<(), Refusal> {
    if let Some(cwd) = &request.cwd
        && !(plain_text(cwd, 4096) && cwd.starts_with('/'))
    {
        return Err(refused(400, "cwd must be an absolute path"));
    }
    for (name, value) in &request.env {
        if !CARRIED_ENV.contains(&name.as_str()) || !plain_text(value, 256) {
            return Err(refused(400, format!("env {name} cannot be carried")));
        }
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Failed,
    /// Another request of the same key is still running.
    Running,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response {
    pub id: String,
    pub status: Status,
    #[serde(default)]
    pub output: String,
    #[serde(default)]
    pub error: String,
}

/// `status` is the HTTP status the daemon answers with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub error: String,
}

fn refused(status: u16, error: impl Into<String>) -> Refusal {
    Refusal {
        status,
        error: error.into(),
    }
}

/// A word that is safe as one command-line argument: not empty, no leading dash, no whitespace or control characters.
fn is_word(text: &str) -> bool {
    is_token(text, 256)
}

fn is_token(text: &str, max: usize) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && text.len() <= max
        && !text
            .chars()
            .any(|item| item.is_whitespace() || item.is_control())
}

fn word<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, Refusal> {
    match args.get(key).and_then(Value::as_str) {
        Some(text) if is_word(text) => Ok(text),
        _ => Err(refused(400, format!("args.{key} must be a plain word"))),
    }
}

fn flag(args: &Map<String, Value>, key: &str) -> Result<bool, Refusal> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(refused(400, format!("args.{key} must be a boolean"))),
    }
}

/// `owner/repo#number`, as `watch toggle` and `prs act` take it.
fn pr_ref<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, Refusal> {
    let reference = args.get(key).and_then(Value::as_str);
    reference
        .filter(|text| {
            text.split_once('#').is_some_and(|(repo, number)| {
                !number.is_empty()
                    && number.bytes().all(|byte| byte.is_ascii_digit())
                    && !repo.starts_with('-')
                    && !repo.contains("/-")
                    && repo.parse::<RepoSlug>().is_ok()
            })
        })
        .ok_or_else(|| refused(400, format!("args.{key} must look like owner/repo#number")))
}

fn count(args: &Map<String, Value>, key: &str) -> Result<String, Refusal> {
    args.get(key)
        .and_then(Value::as_u64)
        .map(|number| number.to_string())
        .ok_or_else(|| refused(400, format!("args.{key} must be a whole number")))
}

fn head_sha<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, Refusal> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|text| {
            text.len() <= 64
                && !text.is_empty()
                && text.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        .ok_or_else(|| refused(400, format!("args.{key} must be a commit hash")))
}

/// The review comments to store as findings, a JSON list.
fn push_notes(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    if args.contains_key("notes") {
        line.extend(["--notes".to_owned(), text(args, "notes")?.to_owned()]);
    }
    Ok(())
}

/// The text goes after `--` when it starts with a dash.
fn push_typed(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    let typed = free_text(args, "text")?;
    if typed.starts_with('-') {
        line.push("--".to_owned());
    }
    line.push(typed.to_owned());
    Ok(())
}

/// A leading dash is fine where the receiving command takes the text as a value or after `--`.
fn free_text<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, Refusal> {
    match args.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() && value.len() <= BODY_MAX / 2 => Ok(value),
        _ => Err(refused(400, format!("args.{key} must be non-empty text"))),
    }
}

fn text<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, Refusal> {
    match args.get(key).and_then(Value::as_str) {
        Some(value)
            if !value.is_empty() && !value.starts_with('-') && value.len() <= BODY_MAX / 2 =>
        {
            Ok(value)
        }
        _ => Err(refused(
            400,
            format!("args.{key} must be non-empty text that does not start with a dash"),
        )),
    }
}

/// Unknown keys are refused so a typo never runs a different command.
fn only(args: &Map<String, Value>, known: &[&str]) -> Result<(), Refusal> {
    args.keys()
        .find(|key| !known.contains(&key.as_str()))
        .map_or(Ok(()), |key| {
            Err(refused(400, format!("unknown argument {key}")))
        })
}

/// # Errors
/// A 409 for another schema version, a 400 for an empty key or client, an unknown action or bad arguments.
pub fn refuse(request: &Request) -> Result<Action, Refusal> {
    if request.version != SCHEMA_VERSION {
        return Err(refused(
            409,
            format!(
                "action schema version mismatch: server {SCHEMA_VERSION}, client {}",
                request.version
            ),
        ));
    }
    if !is_word(&request.idempotency_key) || !is_word(&request.client_id) {
        return Err(refused(
            400,
            "idempotencyKey and clientId must be plain words",
        ));
    }
    let action = Action::parse(&request.action)
        .ok_or_else(|| refused(400, format!("unknown action {}", request.action)))?;
    argv(action, &request.args)?;
    refuse_scene(request)?;
    if action.needs_human() && request.human_token.as_deref().is_none_or(str::is_empty) {
        return Err(refused(
            403,
            format!("{} needs the human token", action.name()),
        ));
    }
    Ok(action)
}

fn app_verb(action: Action) -> &'static str {
    if action == Action::AppStart {
        "start"
    } else if action == Action::AppStop {
        "stop"
    } else {
        "restart"
    }
}

fn app_args(
    action: Action,
    args: &Map<String, Value>,
    line: &mut Vec<String>,
) -> Result<(), Refusal> {
    only(args, &["workspace", "id", "repo"])?;
    line.push(word(args, "id")?.to_owned());
    line.push(app_verb(action).to_owned());
    line.extend(["--ws".to_owned(), word(args, "workspace")?.to_owned()]);
    if args.contains_key("repo") {
        line.extend(["--repo".to_owned(), word(args, "repo")?.to_owned()]);
    }
    Ok(())
}

fn top_args(
    action: Action,
    args: &Map<String, Value>,
    line: &mut Vec<String>,
) -> Result<(), Refusal> {
    match action {
        Action::AppStart | Action::AppStop | Action::AppRestart => app_args(action, args, line)?,
        Action::ButtonRun => {
            only(args, &["workspace", "repo", "id"])?;
            line.push(word(args, "id")?.to_owned());
            line.extend(["--ws".to_owned(), word(args, "workspace")?.to_owned()]);
            line.extend(["--repo".to_owned(), word(args, "repo")?.to_owned()]);
        }
        Action::SilenceToggle => {
            only(args, &["url", "on"])?;
            line.push(word(args, "url")?.to_owned());
            if flag(args, "on")? {
                line.push("--on".to_owned());
            }
        }
        Action::WatchToggle | Action::WatchWake => {
            only(args, &["ref"])?;
            line.push(pr_ref(args, "ref")?.to_owned());
        }
        Action::PrReady
        | Action::PrDraft
        | Action::PrMerge
        | Action::PrUpdate
        | Action::PrRerun
        | Action::PrAuto
        | Action::PrNoAuto => {
            only(args, &["ref", "head"])?;
            line.push(pr_ref(args, "ref")?.to_owned());
            if args.contains_key("head") {
                line.extend(["--head".to_owned(), head_sha(args, "head")?.to_owned()]);
            }
        }
        Action::ProposalDecide => proposal_decide_args(args, line)?,
        Action::Start
        | Action::New
        | Action::Rm
        | Action::RmBackup
        | Action::Icebox
        | Action::Thaw
        | Action::Relaunch
        | Action::Send
        | Action::ArtifactLink
        | Action::ShipRequest
        | Action::InboxRetry
        | Action::BindingRun
        | Action::ThreadReply
        | Action::ThreadResolve
        | Action::PendingComment
        | Action::PendingSubmit
        | Action::FindingDecide
        | Action::SettingsSave
        | Action::Override
        | Action::RepoAdd
        | Action::RequestApprove
        | Action::RequestDeny
        | Action::RequestStop
        | Action::ProposalApply
        | Action::ProposalReject
        | Action::CiRerun
        | Action::LayoutChoose
        | Action::LayoutPane
        | Action::Model
        | Action::ReviewApprove
        | Action::ReviewToggle
        | Action::ReviewSend
        | Action::ReviewDismiss
        | Action::ReviewAsk
        | Action::ReviewDraft
        | Action::ReviewSummary
        | Action::FitHeights
        | Action::FitWidths
        | Action::DiffPanelClose
        | Action::DiffPanelTouch
        | Action::Next
        | Action::DiffPatch
        | Action::CheckMove
        | Action::CheckKill
        | Action::CheckAgain
        | Action::GuessDecide
        | Action::LevelMapping
        | Action::ArmadaPause
        | Action::ArmadaResume
        | Action::ArmadaRetry
        | Action::ArmadaFocus
        | Action::ArmadaPriority
        | Action::ArmadaRm
        | Action::LoopStart
        | Action::LoopStop
        | Action::Block
        | Action::Add
        | Action::AdminStart
        | Action::LocalReviewClear
        | Action::FixMain
        | Action::AgentStop
        | Action::FinishedRestart => {}
    }
    Ok(())
}

fn send_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "text", "notes"])?;
    line.push(word(args, "workspace")?.to_owned());
    push_notes(args, line)?;
    push_typed(args, line)
}

fn link_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "url"])?;
    line.extend(["--kind".to_owned(), "link".to_owned()]);
    line.extend(["--ws".to_owned(), word(args, "workspace")?.to_owned()]);
    line.push(word(args, "url")?.to_owned());
    Ok(())
}

fn proposal_decide_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "id", "rev", "verdict", "note"])?;
    line.push(count(args, "id")?);
    line.push(count(args, "rev")?);
    let verdict = word(args, "verdict")?;
    if !matches!(verdict, "approve" | "deny" | "change" | "edit" | "rewrite") {
        return Err(refused(
            400,
            "args.verdict must be approve, deny, change, edit or rewrite",
        ));
    }
    line.push(verdict.to_owned());
    let noted = args.contains_key("note");
    let required = matches!(verdict, "change" | "rewrite");
    if (required && !noted) || (verdict == "edit" && noted) {
        return Err(refused(
            400,
            "args.note is needed with change and rewrite and never goes with edit",
        ));
    }
    if args.contains_key("note") {
        line.extend(["--note".to_owned(), free_text(args, "note")?.to_owned()]);
    }
    line.extend(["--ws".to_owned(), word(args, "workspace")?.to_owned()]);
    Ok(())
}

fn review_toggle_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "id", "keep", "at"])?;
    let Some(keep) = args.get("keep").and_then(Value::as_bool) else {
        return Err(refused(400, "args.keep must be a boolean".to_owned()));
    };
    line.push(word(args, "id")?.to_owned());
    line.push(if keep { "--keep" } else { "--drop" }.to_owned());
    line.push("--ws".to_owned());
    line.push(word(args, "workspace")?.to_owned());
    line.push("--at".to_owned());
    line.push(word(args, "at")?.to_owned());
    Ok(())
}

fn review_dismiss_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace"])?;
    line.extend(["--ws".to_owned(), word(args, "workspace")?.to_owned()]);
    Ok(())
}

fn number_arg(args: &Map<String, Value>, key: &str) -> Result<Option<u64>, Refusal> {
    args.get(key)
        .map(|value| {
            value
                .as_u64()
                .ok_or_else(|| refused(400, format!("args.{key} must be a whole number")))
        })
        .transpose()
}

/// A new comment names a `file` and `line` or a `finding`; an `id` edits it with `body` or drops it with `discard`.
fn review_draft_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(
        args,
        &[
            "workspace",
            "id",
            "finding",
            "at",
            "head",
            "file",
            "line",
            "left",
            "body",
            "discard",
        ],
    )?;
    if let Some(id) = number_arg(args, "id")? {
        line.push(id.to_string());
    }
    line.extend(["--ws".to_owned(), word(args, "workspace")?.to_owned()]);
    if args.contains_key("file") {
        line.extend(["--file".to_owned(), free_text(args, "file")?.to_owned()]);
    }
    if let Some(at) = number_arg(args, "line")? {
        line.extend(["--line".to_owned(), at.to_string()]);
    }
    if let Some(id) = number_arg(args, "finding")? {
        line.extend(["--finding".to_owned(), id.to_string()]);
    }
    if args.contains_key("at") {
        line.extend(["--at".to_owned(), word(args, "at")?.to_owned()]);
    }
    if args.contains_key("head") {
        line.extend(["--head".to_owned(), word(args, "head")?.to_owned()]);
    }
    if flag(args, "left")? {
        line.push("--left".to_owned());
    }
    if flag(args, "discard")? {
        line.push("--discard".to_owned());
    }
    if args.contains_key("body") {
        line.extend(["--body".to_owned(), free_text(args, "body")?.to_owned()]);
    }
    Ok(())
}

fn review_summary_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "body", "write"])?;
    line.extend(["--ws".to_owned(), word(args, "workspace")?.to_owned()]);
    if flag(args, "write")? {
        line.push("--write".to_owned());
    } else {
        let Some(body) = args.get("body").and_then(Value::as_str) else {
            return Err(refused(400, "args.body must be a string".to_owned()));
        };
        line.extend(["--body".to_owned(), body.to_owned()]);
    }
    Ok(())
}

fn review_ask_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "question", "file", "line"])?;
    line.extend(["--ws".to_owned(), word(args, "workspace")?.to_owned()]);
    if args.contains_key("file") {
        line.extend(["--file".to_owned(), free_text(args, "file")?.to_owned()]);
    }
    if let Some(at) = args.get("line") {
        let Some(at) = at.as_u64() else {
            return Err(refused(400, "args.line must be a whole number".to_owned()));
        };
        line.extend(["--line".to_owned(), at.to_string()]);
    }
    line.extend(["--".to_owned(), free_text(args, "question")?.to_owned()]);
    Ok(())
}

fn review_send_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "event", "at", "force", "rev"])?;
    let rev = number_arg(args, "rev")?;
    let (verb, extra) = match word(args, "event")? {
        "comment" => ("post", None),
        "request-changes" => ("post", Some("--request-changes")),
        "approve" => ("approve", None),
        _ => {
            return Err(refused(
                400,
                "args.event must be comment, request-changes or approve".to_owned(),
            ));
        }
    };
    line.push(verb.to_owned());
    line.extend(extra.map(str::to_owned));
    line.push("--ws".to_owned());
    line.push(word(args, "workspace")?.to_owned());
    line.push("--at".to_owned());
    line.push(word(args, "at")?.to_owned());
    if flag(args, "force")? {
        line.push("--force".to_owned());
    }
    if let Some(rev) = rev {
        line.extend(["--rev".to_owned(), rev.to_string()]);
    }
    Ok(())
}

/// Text for `git apply` starts with `diff` or `---`, so a dash is fine after its flag.
fn patch_text<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, Refusal> {
    match args.get(key).and_then(Value::as_str) {
        Some(value) if !value.is_empty() && value.len() <= BODY_MAX / 2 => Ok(value),
        _ => Err(refused(
            400,
            format!(
                "args.{key} must be a non-empty patch of at most {} bytes",
                BODY_MAX / 2
            ),
        )),
    }
}

/// `diff patch <workspace> <repo> <kind> --patch <text>`.
fn binding_key<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, Refusal> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|text| {
            matches!(text.as_bytes(), [only] if only.is_ascii_graphic()) || is_chord(text)
        })
        .ok_or_else(|| refused(400, format!("args.{key} must be one key or chord")))
}

/// A window chord such as `alt-g`; the config it is looked up in decides which exist.
fn is_chord(text: &str) -> bool {
    ["ctrl-", "alt-", "super-"]
        .iter()
        .any(|modifier| text.starts_with(modifier) && text.len() > modifier.len())
        && text.len() <= 32
        && text.bytes().all(|byte| byte.is_ascii_graphic())
}

fn binding_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(
        args,
        &["key", "digest", "id", "ws", "url", "repo", "repos", "text"],
    )?;
    let key = binding_key(args, "key")?;
    line.push(key.to_owned());
    line.push(word(args, "digest")?.to_owned());
    // A chord acts on the focused workspace, if any; a character key on a ticket row.
    line.push(match (is_chord(key), args.contains_key("ws")) {
        (true, true) => word(args, "ws")?.to_owned(),
        (true, false) => String::new(),
        (false, _) => word(args, "id")?.to_owned(),
    });
    for name in ["url", "repo", "repos"] {
        line.push(if args.contains_key(name) {
            text(args, name)?.to_owned()
        } else {
            String::new()
        });
    }
    if args.contains_key("text") {
        line.push(free_text(args, "text")?.to_owned());
    }
    Ok(())
}

fn thread_args(
    action: Action,
    args: &Map<String, Value>,
    line: &mut Vec<String>,
) -> Result<(), Refusal> {
    let replies = action == Action::ThreadReply;
    only(
        args,
        if replies {
            &["thread", "body"]
        } else {
            &["thread"]
        },
    )?;
    line.push(word(args, "thread")?.to_owned());
    if replies {
        line.push(free_text(args, "body")?.to_owned());
    }
    Ok(())
}

fn finding_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "id", "outcome"])?;
    let outcome = word(args, "outcome")?;

    if !matches!(outcome, "actioned" | "dismissed") {
        return Err(refused(
            400,
            "args.outcome must be actioned or dismissed".to_owned(),
        ));
    }
    line.extend([word(args, "workspace")?, text(args, "id")?, outcome].map(str::to_owned));
    Ok(())
}

fn thaw_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "prompt", "notes"])?;
    line.push(word(args, "workspace")?.to_owned());
    push_notes(args, line)?;
    if args.contains_key("prompt") {
        line.extend(["--prompt".to_owned(), text(args, "prompt")?.to_owned()]);
    }
    Ok(())
}

fn pending_args(
    action: Action,
    args: &Map<String, Value>,
    line: &mut Vec<String>,
) -> Result<(), Refusal> {
    if action == Action::PendingSubmit {
        pending_submit_args(args, line)
    } else {
        pending_comment_args(args, line)
    }
}

/// The `repo` and `number` every pending review action names.
fn pull_args(args: &Map<String, Value>) -> Result<(String, String), Refusal> {
    let repo = word(args, "repo")?;
    if repo.split('/').count() != 2 {
        return Err(refused(400, "args.repo must be owner/name"));
    }
    Ok((repo.to_owned(), count(args, "number")?))
}

/// One word holding the checked arguments as JSON, which obd reads back: a comment has too many optional parts for flags.
/// A new comment names `file` and `line`; an `id` edits it with `body` or drops it with `discard`.
fn pending_comment_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(
        args,
        &[
            "repo",
            "number",
            "head",
            "file",
            "line",
            "start",
            "startLeft",
            "left",
            "id",
            "body",
            "discard",
        ],
    )?;
    pull_args(args)?;
    flag(args, "left")?;
    flag(args, "startLeft")?;
    if args.contains_key("head") {
        word(args, "head")?;
    }
    let discard = flag(args, "discard")?;
    if args.contains_key("id") {
        word(args, "id")?;
    } else {
        if discard {
            return Err(refused(400, "args.discard needs args.id"));
        }
        free_text(args, "file")?;
        count(args, "line")?;
        if args.contains_key("start") {
            count(args, "start")?;
        }
    }
    if !discard {
        free_text(args, "body")?;
    }
    line.push(Value::Object(args.clone()).to_string());
    Ok(())
}

fn pending_submit_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["repo", "number", "event", "body"])?;
    let (repo, number) = pull_args(args)?;
    let event = match word(args, "event")? {
        "comment" => "COMMENT",
        "approve" => "APPROVE",
        "request-changes" => "REQUEST_CHANGES",
        _ => {
            return Err(refused(
                400,
                "args.event must be comment, request-changes or approve",
            ));
        }
    };
    let body = match args.get("body").and_then(Value::as_str) {
        Some(body) if body.len() <= BODY_MAX / 2 => body,
        _ => return Err(refused(400, "args.body must be a string")),
    };
    line.extend([repo, number, event.to_owned(), body.to_owned()]);
    Ok(())
}

/// One word holding the changes as a JSON array, which obd reads back.
fn settings_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["changes"])?;
    let changes = free_text(args, "changes")?;
    let listed =
        serde_json::from_str::<Vec<Map<String, Value>>>(changes).is_ok_and(|list| !list.is_empty());
    if !listed {
        return Err(refused(400, "args.changes must be a JSON array of changes"));
    }
    line.push(changes.to_owned());
    Ok(())
}

fn diff_patch_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "repo", "kind", "patch"])?;
    line.push(word(args, "workspace")?.to_owned());
    line.push(word(args, "repo")?.to_owned());
    let kind = word(args, "kind")?;
    if !matches!(kind, "stage" | "unstage" | "revert") {
        return Err(refused(400, "args.kind must be stage, unstage or revert"));
    }
    line.push(kind.to_owned());
    line.extend(["--patch".to_owned(), patch_text(args, "patch")?.to_owned()]);
    Ok(())
}

fn layout_arg(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["layout"])?;
    match args.get("layout").and_then(Value::as_str) {
        Some(chosen @ ("auto" | "compact" | "wide" | "clear")) => {
            line.push(chosen.to_owned());
            Ok(())
        }
        _ => Err(refused(
            400,
            "args.layout must be auto, compact, wide or clear",
        )),
    }
}

/// `model <ws> [<model>] [--effort <level>] --when-idle`; `default` clears a setting.
fn model_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "model", "effort"])?;

    if !(args.contains_key("model") || args.contains_key("effort")) {
        return Err(refused(400, "args.model or args.effort is needed"));
    }
    line.push(word(args, "workspace")?.to_owned());

    if args.contains_key("model") {
        line.push(word(args, "model")?.to_owned());
    }
    if args.contains_key("effort") {
        line.extend(["--effort".to_owned(), word(args, "effort")?.to_owned()]);
    }
    line.push("--when-idle".to_owned());

    Ok(())
}

/// `layout pane <workspace> <claude|terminal|diff> [--open] [--anchor <pane id>]`.
fn layout_pane_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "pane", "open", "anchor"])?;
    line.push(word(args, "workspace")?.to_owned());
    let pane = word(args, "pane")?;
    if !matches!(pane, "claude" | "terminal" | "diff") {
        return Err(refused(400, "args.pane must be claude, terminal or diff"));
    }
    line.push(pane.to_owned());
    if flag(args, "open")? {
        line.push("--open".to_owned());
    }
    if args.contains_key("anchor") {
        let anchor = word(args, "anchor")?;
        if !is_pane_id(anchor) {
            return Err(refused(400, "args.anchor must be a tmux pane id"));
        }
        line.extend(["--anchor".to_owned(), anchor.to_owned()]);
    }
    Ok(())
}

/// `ci rerun <repo> [--pr <n>] --check <name>`.
fn ci_rerun_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["repo", "pr", "check"])?;
    line.push(word(args, "repo")?.to_owned());
    match args.get("pr") {
        None | Some(Value::Null) => {}
        Some(found) => match found.as_u64().filter(|number| *number > 0) {
            Some(number) => line.extend(["--pr".to_owned(), number.to_string()]),
            None => return Err(refused(400, "args.pr must be a positive number")),
        },
    }
    line.extend(["--check".to_owned(), text(args, "check")?.to_owned()]);
    Ok(())
}

/// As tmux names a pane.
#[must_use]
pub fn is_pane_id(text: &str) -> bool {
    text.strip_prefix('%').is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// `layout fit <pane id> <rows>`.
fn fit_heights_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["pane", "rows"])?;
    let pane = word(args, "pane")?;
    if !is_pane_id(pane) {
        return Err(refused(400, "args.pane must be a tmux pane id"));
    }
    line.push(pane.to_owned());
    line.push(count(args, "rows")?);
    Ok(())
}

/// Causes a frontend may credit a begun removal to.
const RM_CAUSES: [&str; 3] = ["cleanup", "kill", "watching"];

/// `rm <workspace> --backup <digest>`.
fn backup_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "digest"])?;
    line.push(word(args, "workspace")?.to_owned());
    line.extend(["--backup".to_owned(), word(args, "digest")?.to_owned()]);

    Ok(())
}

/// `rm <workspace> [--force]`, or `rm <workspace> --begin [--cause <cause>]`: mark and start the worker, the caller moves the user.
fn rm_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "force", "begin", "cause"])?;
    line.push(word(args, "workspace")?.to_owned());
    let (force, begin) = (flag(args, "force")?, flag(args, "begin")?);
    if force && begin {
        return Err(refused(400, "args.force and args.begin exclude each other"));
    }
    if force {
        line.push("--force".to_owned());
    }
    if begin {
        line.push("--begin".to_owned());
    }
    if args.contains_key("cause") {
        let cause = word(args, "cause")?;
        if !begin || !RM_CAUSES.contains(&cause) {
            return Err(refused(
                400,
                "args.cause is cleanup, kill or watching, and goes with begin",
            ));
        }
        line.extend(["--cause".to_owned(), cause.to_owned()]);
    }
    Ok(())
}

fn command_words(action: Action) -> Vec<String> {
    match action {
        Action::RequestApprove => vec!["request".to_owned(), "approve-shown".to_owned()],
        Action::RequestDeny => vec!["request".to_owned(), "deny-shown".to_owned()],
        Action::RequestStop => vec!["request".to_owned(), "stop-shown".to_owned()],
        Action::ProposalApply => vec!["guard".to_owned(), "apply-shown".to_owned()],
        Action::ProposalReject => vec!["guard".to_owned(), "reject-shown".to_owned()],
        Action::CiRerun => vec!["ci".to_owned(), "rerun".to_owned()],
        Action::LayoutChoose => vec!["layout".to_owned(), "choose".to_owned()],
        Action::LayoutPane => vec!["layout".to_owned(), "pane".to_owned()],
        Action::DiffPatch => vec!["diff".to_owned(), "patch".to_owned()],
        Action::ReviewApprove => vec!["review".to_owned(), "approve".to_owned()],
        Action::ReviewToggle => vec!["review".to_owned(), "toggle".to_owned()],
        Action::ReviewSend => vec!["review".to_owned()],
        Action::ReviewDismiss => vec!["review".to_owned(), "dismiss".to_owned()],
        Action::ReviewAsk => vec!["review".to_owned(), "ask".to_owned()],
        Action::ReviewDraft => vec!["review".to_owned(), "draft".to_owned()],
        Action::ReviewSummary => vec!["review".to_owned(), "summary".to_owned()],
        Action::FitHeights => vec!["layout".to_owned(), "fit".to_owned()],
        Action::FitWidths => vec!["widths".to_owned()],
        Action::ArtifactLink => vec!["artifacts".to_owned(), "add".to_owned()],
        Action::DiffPanelClose | Action::DiffPanelTouch => panel_command(action),
        Action::CheckMove => vec!["check-queue".to_owned(), "move".to_owned()],
        Action::CheckKill => vec!["check-queue".to_owned(), "kill".to_owned()],
        Action::CheckAgain => vec!["check".to_owned()],
        Action::Start
        | Action::New
        | Action::Rm
        | Action::Icebox
        | Action::Thaw
        | Action::Relaunch
        | Action::Send
        | Action::ShipRequest
        | Action::InboxRetry
        | Action::Model
        | Action::Next
        | Action::BindingRun
        | Action::ThreadReply
        | Action::ThreadResolve
        | Action::PendingComment
        | Action::PendingSubmit
        | Action::FindingDecide
        | Action::SettingsSave
        | Action::Override
        | Action::Block
        | Action::Add
        | Action::AgentStop => {
            vec![action.name().to_owned()]
        }
        Action::AdminStart => vec!["admin".to_owned(), "start".to_owned()],
        Action::RepoAdd => vec!["repo".to_owned(), "add".to_owned()],
        Action::FixMain => vec!["start".to_owned()],
        Action::FinishedRestart => vec!["restart".to_owned()],
        Action::LocalReviewClear => vec!["local-review".to_owned(), "clear".to_owned()],
        Action::RmBackup => vec!["rm".to_owned()],
        Action::AppStart | Action::AppStop | Action::AppRestart => vec!["app".to_owned()],
        Action::ButtonRun => vec!["top".to_owned(), "run".to_owned()],
        Action::WatchToggle => vec!["watch".to_owned(), "toggle".to_owned()],
        Action::PrReady => vec!["prs".to_owned(), "act".to_owned(), "ready".to_owned()],
        Action::PrDraft => vec!["prs".to_owned(), "act".to_owned(), "draft".to_owned()],
        Action::PrMerge => vec!["prs".to_owned(), "act".to_owned(), "merge".to_owned()],
        Action::PrUpdate => vec!["prs".to_owned(), "act".to_owned(), "update".to_owned()],
        Action::PrRerun => vec!["prs".to_owned(), "act".to_owned(), "rerun".to_owned()],
        Action::PrAuto => vec!["prs".to_owned(), "act".to_owned(), "auto".to_owned()],
        Action::PrNoAuto => vec!["prs".to_owned(), "act".to_owned(), "no-auto".to_owned()],
        Action::WatchWake => vec!["watch".to_owned(), "wake".to_owned()],
        Action::ProposalDecide => vec!["propose-ui".to_owned(), "decide".to_owned()],
        Action::SilenceToggle => vec!["silence".to_owned(), "toggle".to_owned()],
        Action::GuessDecide => vec!["worklist".to_owned(), "guess".to_owned()],
        Action::LevelMapping => vec!["worklist".to_owned(), "levels".to_owned()],
        Action::ArmadaPause => vec!["armada".to_owned(), "pause".to_owned()],
        Action::ArmadaResume => vec!["armada".to_owned(), "resume".to_owned()],
        Action::ArmadaRetry => vec!["armada".to_owned(), "retry".to_owned()],
        Action::ArmadaFocus => vec!["armada".to_owned(), "focus".to_owned()],
        Action::ArmadaPriority => vec!["armada".to_owned(), "priority".to_owned()],
        Action::ArmadaRm => vec!["armada".to_owned(), "rm".to_owned()],
        Action::LoopStart => vec!["armada".to_owned(), "loop".to_owned()],
        Action::LoopStop => vec!["armada".to_owned(), "pause".to_owned(), "loop".to_owned()],
    }
}

fn panel_command(action: Action) -> Vec<String> {
    let verb = if action == Action::DiffPanelTouch {
        "touch"
    } else {
        "close"
    };
    vec!["diff".to_owned(), "panel".to_owned(), verb.to_owned()]
}

fn panel_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "seq"])?;
    line.push("--ws".to_owned());
    line.push(word(args, "workspace")?.to_owned());
    if args.contains_key("seq") {
        line.extend(["--seq".to_owned(), word(args, "seq")?.to_owned()]);
    }
    Ok(())
}

/// The command line an action stands for, from the words of the command on.
///
/// # Errors
/// A 400 naming the argument that is missing, mistyped or unknown.
pub fn argv(action: Action, args: &Map<String, Value>) -> Result<Vec<String>, Refusal> {
    let mut line = command_words(action);
    match action {
        Action::RequestApprove => {
            only(args, &["id", "digest", "workspace"])?;
            line.push(word(args, "id")?.to_owned());
            line.push(word(args, "digest")?.to_owned());
            if flag(args, "workspace")? {
                line.push("--workspace".to_owned());
            }
        }
        Action::RequestDeny => {
            only(args, &["id", "digest", "note"])?;
            line.push(word(args, "id")?.to_owned());
            line.push(word(args, "digest")?.to_owned());
            if args.contains_key("note") {
                line.extend(["--note".to_owned(), free_text(args, "note")?.to_owned()]);
            }
        }
        Action::ProposalApply | Action::ProposalReject | Action::RequestStop => {
            only(args, &["id", "digest"])?;
            line.extend([word(args, "id")?, word(args, "digest")?].map(str::to_owned));
        }
        Action::Next | Action::FitWidths | Action::LoopStop => only(args, &[])?,
        Action::LoopStart => loop_args(args, &mut line)?,
        Action::CheckMove | Action::CheckKill => check_args(action, args, &mut line)?,
        Action::CheckAgain => again_args(args, &mut line)?,
        Action::GuessDecide => guess_args(args, &mut line)?,
        Action::LevelMapping => level_args(args, &mut line)?,
        Action::ShipRequest
        | Action::InboxRetry
        | Action::AgentStop
        | Action::ArmadaPause
        | Action::ArmadaResume
        | Action::ArmadaRetry => {
            words_args(action, args, &mut line)?;
        }
        Action::FixMain => fix_main_args(args, &mut line)?,
        Action::FinishedRestart => restart_args(args, &mut line)?,
        Action::ArmadaFocus | Action::ArmadaPriority | Action::ArmadaRm => {
            armada_args(action, args, &mut line)?;
        }
        Action::LayoutChoose => layout_arg(args, &mut line)?,
        Action::LayoutPane => layout_pane_args(args, &mut line)?,
        Action::Model => model_args(args, &mut line)?,
        Action::FitHeights => fit_heights_args(args, &mut line)?,
        Action::DiffPatch => diff_patch_args(args, &mut line)?,
        Action::BindingRun => binding_args(args, &mut line)?,
        Action::ThreadReply | Action::ThreadResolve => thread_args(action, args, &mut line)?,
        Action::PendingComment | Action::PendingSubmit => pending_args(action, args, &mut line)?,
        Action::FindingDecide => finding_args(args, &mut line)?,
        Action::SettingsSave => settings_args(args, &mut line)?,
        Action::Override => override_args(args, &mut line)?,
        Action::RepoAdd => {
            only(args, &["name", "url"])?;
            line.extend([word(args, "name")?, text(args, "url")?].map(str::to_owned));
        }
        Action::DiffPanelClose | Action::DiffPanelTouch => panel_args(args, &mut line)?,
        Action::ReviewApprove => {
            only(args, &["workspace", "since"])?;
            line.push(word(args, "workspace")?.to_owned());
            line.push(word(args, "since")?.to_owned());
        }
        Action::ReviewToggle => review_toggle_args(args, &mut line)?,
        Action::ReviewSend => review_send_args(args, &mut line)?,
        Action::ReviewDismiss => review_dismiss_args(args, &mut line)?,
        Action::ReviewAsk => review_ask_args(args, &mut line)?,
        Action::ReviewDraft => review_draft_args(args, &mut line)?,
        Action::ReviewSummary => review_summary_args(args, &mut line)?,
        Action::CiRerun => ci_rerun_args(args, &mut line)?,
        Action::Icebox => icebox_args(args, &mut line)?,
        Action::Thaw => thaw_args(args, &mut line)?,
        Action::Relaunch => relaunch_args(args, &mut line)?,
        Action::Rm => rm_args(args, &mut line)?,
        Action::RmBackup => backup_args(args, &mut line)?,
        Action::Send => send_args(args, &mut line)?,
        Action::ArtifactLink => link_args(args, &mut line)?,
        Action::AppStart
        | Action::AppStop
        | Action::AppRestart
        | Action::ButtonRun
        | Action::SilenceToggle
        | Action::WatchToggle
        | Action::PrReady
        | Action::PrDraft
        | Action::PrMerge
        | Action::PrUpdate
        | Action::PrRerun
        | Action::PrAuto
        | Action::PrNoAuto
        | Action::WatchWake
        | Action::ProposalDecide => top_args(action, args, &mut line)?,
        Action::Start => start_args(args, &mut line)?,
        Action::New => new_args(args, &mut line)?,
        Action::Block => block_args(args, &mut line)?,
        Action::Add => add_args(args, &mut line)?,
        Action::AdminStart => admin_args(args, &mut line)?,
        Action::LocalReviewClear => clear_args(args, &mut line)?,
    }
    Ok(line)
}

/// `add <repo> --ws <ws>`.
fn add_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "repo"])?;
    line.push(word(args, "repo")?.to_owned());
    line.extend(["--ws".to_owned(), word(args, "workspace")?.to_owned()]);

    Ok(())
}

/// `local-review clear --ws <ws> --since <since>`, refused once the mark is newer than the one shown.
fn clear_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "since"])?;
    line.extend(["--ws".to_owned(), word(args, "workspace")?.to_owned()]);
    line.extend(["--since".to_owned(), word(args, "since")?.to_owned()]);

    Ok(())
}

fn icebox_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "prune", "dropWorktree"])?;
    line.push(word(args, "workspace")?.to_owned());
    if flag(args, "prune")? {
        line.push("--prune".to_owned());
    }
    if flag(args, "dropWorktree")? {
        line.push("--drop-worktree".to_owned());
    }

    Ok(())
}

/// `override set <ws> <key> <value>`, or `override reset <ws> <key>` with no value.
fn override_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "key", "value"])?;
    let value = args
        .contains_key("value")
        .then(|| word(args, "value"))
        .transpose()?;
    let verb = if value.is_some() { "set" } else { "reset" };

    line.push(verb.to_owned());
    line.push(word(args, "workspace")?.to_owned());
    line.push(word(args, "key")?.to_owned());
    line.extend(value.map(str::to_owned));

    Ok(())
}

/// `block <ws> --on <workspace>` or `--on-pr <pr>`: exactly one of the two.
fn block_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "on", "onPr"])?;
    line.push(word(args, "workspace")?.to_owned());
    let (flag, key) = match (args.contains_key("on"), args.contains_key("onPr")) {
        (true, false) => ("--on", "on"),
        (false, true) => ("--on-pr", "onPr"),
        _ => return Err(refused(400, "args needs one of on and onPr")),
    };
    line.extend([flag.to_owned(), word(args, key)?.to_owned()]);

    Ok(())
}

/// `admin start [name] [-r repo]...`.
fn admin_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["name", "repos"])?;
    if args.contains_key("name") {
        line.push(word(args, "name")?.to_owned());
    }
    let Some(repos) = args.get("repos") else {
        return Ok(());
    };
    let repos = repos
        .as_array()
        .and_then(|found| {
            found
                .iter()
                .map(|repo| repo.as_str().filter(|text| is_word(text)))
                .collect::<Option<Vec<_>>>()
        })
        .ok_or_else(|| refused(400, "args.repos must list repo words"))?;
    line.extend(
        repos
            .into_iter()
            .flat_map(|repo| ["-r".to_owned(), repo.to_owned()]),
    );

    Ok(())
}

/// `start <repo> --fix-main`: the command builds the prompt itself.
fn fix_main_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["repo"])?;
    line.push(word(args, "repo")?.to_owned());
    line.push("--fix-main".to_owned());
    Ok(())
}

/// `restart <ws> --at <ms>`, refused once the workspace has ended again since the one shown.
fn restart_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace", "at"])?;
    line.push(word(args, "workspace")?.to_owned());
    line.extend(["--at".to_owned(), word(args, "at")?.to_owned()]);
    Ok(())
}

/// An action whose arguments are all words, in the order the command takes them.
fn words_args(
    action: Action,
    args: &Map<String, Value>,
    line: &mut Vec<String>,
) -> Result<(), Refusal> {
    let by_workspace = matches!(action, Action::ShipRequest | Action::AgentStop);
    let wanted: &[&str] = match (
        by_workspace,
        action == Action::InboxRetry,
        action == Action::ArmadaRetry,
    ) {
        (true, ..) => &["workspace"],
        (_, true, _) => &["workspace", "id"],
        (.., true) => &["name", "item"],
        _ => &["name"],
    };
    only(args, wanted)?;
    for key in wanted {
        let value = match (action, *key) {
            (Action::InboxRetry, "id") => event_id(args)?,
            _ => word(args, key)?,
        };
        line.push(value.to_owned());
    }
    Ok(())
}

/// An inbox event id, which names every check batch it covers and so outgrows a word.
fn event_id(args: &Map<String, Value>) -> Result<&str, Refusal> {
    match args.get("id").and_then(Value::as_str) {
        Some(text) if is_token(text, 4096) => Ok(text),
        _ => Err(refused(400, "args.id must be a plain word".to_owned())),
    }
}

/// `relaunch <workspace> --keep-launch`.
fn relaunch_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["workspace"])?;
    line.push(word(args, "workspace")?.to_owned());
    line.push("--keep-launch".to_owned());
    Ok(())
}

/// `armada focus <name> [<item>]`, where no item clears the focus, `armada priority <name> <n>`, or
/// `armada rm <name> [--workspaces]`.
fn armada_args(
    action: Action,
    args: &Map<String, Value>,
    line: &mut Vec<String>,
) -> Result<(), Refusal> {
    if action == Action::ArmadaRm {
        only(args, &["name", "workspaces", "created"])?;
        line.push(word(args, "name")?.to_owned());
        if flag(args, "workspaces")? {
            line.push("--workspaces".to_owned());
        }
        if args.contains_key("created") {
            line.extend(["--created".to_owned(), word(args, "created")?.to_owned()]);
        }
        return Ok(());
    }
    let value = if action == Action::ArmadaPriority {
        "priority"
    } else {
        "item"
    };
    only(args, &["name", value])?;
    line.push(word(args, "name")?.to_owned());
    if action == Action::ArmadaPriority || args.contains_key(value) {
        line.push(word(args, value)?.to_owned());
    }
    Ok(())
}

/// `armada loop <repo>#<id>... --at-once <n>`.
fn loop_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["items", "atOnce"])?;
    let items: Vec<&str> = args
        .get("items")
        .and_then(Value::as_array)
        .and_then(|found| {
            found
                .iter()
                .map(|item| {
                    item.as_str()
                        .filter(|text| is_word(text) && text.contains('#'))
                })
                .collect::<Option<_>>()
        })
        .filter(|found: &Vec<&str>| !found.is_empty())
        .ok_or_else(|| refused(400, "args.items must list repo#id words"))?;
    let at_once = count(args, "atOnce")?;
    if !matches!(at_once.as_str(), "1" | "2" | "3") {
        return Err(refused(400, "args.atOnce must be 1, 2 or 3"));
    }
    line.extend(items.into_iter().map(str::to_owned));
    line.extend(["--at-once".to_owned(), at_once]);

    Ok(())
}

fn level_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["mapping"])?;
    line.push(free_text(args, "mapping")?.to_owned());

    Ok(())
}

fn guess_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(
        args,
        &["blocked", "blocker", "verdict", "blockedUrl", "blockerUrl"],
    )?;
    let verdict = word(args, "verdict")?;
    if !matches!(verdict, "link" | "not-blocked") {
        return Err(refused(400, format!("unknown verdict {verdict}")));
    }
    for name in ["blocked", "blocker", "verdict"] {
        line.push(word(args, name)?.to_owned());
    }
    // the pages of GitHub items, which a link is written by; both or neither
    if args.contains_key("blockedUrl") || args.contains_key("blockerUrl") {
        line.push(word(args, "blockedUrl")?.to_owned());
        line.push(word(args, "blockerUrl")?.to_owned());
    }

    Ok(())
}

fn new_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["name", "repo"])?;
    line.push(word(args, "name")?.to_owned());
    if args.contains_key("repo") {
        line.extend(["--repo".to_owned(), word(args, "repo")?.to_owned()]);
    }

    Ok(())
}

fn start_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["repo", "id", "prompt"])?;
    line.push(word(args, "repo")?.to_owned());
    line.push(word(args, "id")?.to_owned());
    if args.contains_key("prompt") {
        line.extend(["--prompt".to_owned(), text(args, "prompt")?.to_owned()]);
    }

    Ok(())
}

/// The words after `overbridge check` of a command that can run again as it is: no shell syntax, and no
/// workspace of its own.
#[must_use]
pub fn check_words(command: &str) -> Option<Vec<&str>> {
    let plain = |word: &&str| {
        word.chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "_@%+=:,./-".contains(ch))
    };
    let words: Vec<&str> = command
        .trim()
        .split(' ')
        .filter(|word| !word.is_empty())
        .collect();
    let ["overbridge", "check", rest @ ..] = words.as_slice() else {
        return None;
    };
    let own_workspace = rest
        .iter()
        .take_while(|word| **word != "--")
        .any(|word| word.starts_with("--ws"));
    let repo = rest.first().is_some_and(|repo| !repo.starts_with('-'));

    (repo && !own_workspace && words.iter().all(plain)).then(|| rest.to_vec())
}

fn again_args(args: &Map<String, Value>, line: &mut Vec<String>) -> Result<(), Refusal> {
    only(args, &["ws", "command"])?;
    let ws = word(args, "ws")?;
    let words = args
        .get("command")
        .and_then(Value::as_str)
        .and_then(check_words)
        .ok_or_else(|| refused(400, "args.command must be a plain overbridge check command"))?;
    let mut words = words.into_iter().map(str::to_owned);
    line.extend(words.next());
    line.extend(["--ws".to_owned(), ws.to_owned()]);
    line.extend(words);

    Ok(())
}

fn check_args(
    action: Action,
    args: &Map<String, Value>,
    line: &mut Vec<String>,
) -> Result<(), Refusal> {
    if action == Action::CheckKill {
        only(args, &["id"])?;
        line.push(word(args, "id")?.to_owned());
    } else {
        only(args, &["id", "to"])?;
        line.push(word(args, "id")?.to_owned());
        let to = word(args, "to")?;
        if !matches!(to, "up" | "down" | "top" | "bottom") {
            return Err(refused(400, "args.to must be up, down, top or bottom"));
        }
        line.push(to.to_owned());
    }
    Ok(())
}

/// The inverse of [`argv`]: `None` for anything else (another flag, a missing word, a command that is not an action),
/// so the caller runs it itself and reports its own usage error.
#[must_use]
pub fn from_words(words: &[String]) -> Option<(Action, Map<String, Value>)> {
    if let Some(found) = top_from_words(words).or_else(|| fit_from_words(words)) {
        return Some(found);
    }
    let (name, rest) = words.split_first()?;
    // the daemon cannot tell an agent's `model` from the user's, so the CLI always runs it itself; `new` repeats and shortens flags, which only the command reads
    let action = Action::parse(name)
        .filter(|found| !found.needs_human() && !matches!(found, Action::Model | Action::New))?;
    if action == Action::Next {
        return rest.is_empty().then(|| (action, Map::new()));
    }
    let (mut args, mut tail) = (Map::new(), rest.iter());
    let first = tail.next()?;
    let lead = if action == Action::Start {
        "repo"
    } else {
        "workspace"
    };
    args.insert(lead.to_owned(), Value::String(first.clone()));
    let rest: Vec<&str> = tail.map(String::as_str).collect();
    match (action, rest.as_slice()) {
        (Action::Send, [text]) => {
            args.insert("text".to_owned(), Value::String((*text).to_owned()));
        }
        (Action::Send, ["--notes", notes, text]) => {
            args.insert("notes".to_owned(), Value::String((*notes).to_owned()));
            args.insert("text".to_owned(), Value::String((*text).to_owned()));
        }
        // a flag in the id's place is another kind of start, which the command reads itself
        (Action::Start, [id, flags @ ..]) if !id.starts_with('-') => {
            args.insert("id".to_owned(), Value::String((*id).to_owned()));
            prompt_flag(&mut args, flags)?;
        }
        (Action::Thaw, ["--notes", notes, flags @ ..]) => {
            args.insert("notes".to_owned(), Value::String((*notes).to_owned()));
            prompt_flag(&mut args, flags)?;
        }
        (Action::Thaw, flags) => prompt_flag(&mut args, flags)?,
        (Action::Rm, []) => {}
        (Action::Rm, ["--backup", digest]) => {
            args.insert("digest".to_owned(), Value::String((*digest).to_owned()));

            return Some((Action::RmBackup, args));
        }
        (Action::Rm, ["--force"]) => {
            args.insert("force".to_owned(), Value::Bool(true));
        }
        (Action::Rm, ["--begin"]) => {
            args.insert("begin".to_owned(), Value::Bool(true));
        }
        (Action::Rm, ["--begin", "--cause", cause] | ["--cause", cause, "--begin"]) => {
            args.insert("begin".to_owned(), Value::Bool(true));
            args.insert("cause".to_owned(), Value::String((*cause).to_owned()));
        }
        (Action::Icebox, flags) => {
            for flag in flags {
                let key = match *flag {
                    "--prune" => "prune",
                    "--drop-worktree" => "dropWorktree",
                    _ => return None,
                };
                args.insert(key.to_owned(), Value::Bool(true));
            }
        }
        _ => return None,
    }
    argv(action, &args).ok()?;
    Some((action, args))
}

fn top_from_words(words: &[String]) -> Option<(Action, Map<String, Value>)> {
    let line: Vec<&str> = words.iter().map(String::as_str).collect();
    let mut args = Map::new();
    let mut open_only = false;
    let mut put = |key: &str, value: &str| {
        args.insert(key.to_owned(), Value::String(value.to_owned()));
    };
    let action = match line.as_slice() {
        [
            "app",
            id,
            verb @ ("start" | "stop" | "restart"),
            "--ws",
            workspace,
            tail @ ..,
        ] => {
            put("id", id);
            put("workspace", workspace);
            match tail {
                [] => {}
                ["--repo", repo] => put("repo", repo),
                _ => return None,
            }
            match *verb {
                "start" => Action::AppStart,
                "stop" => Action::AppStop,
                _ => Action::AppRestart,
            }
        }
        ["layout", "pane", workspace, pane, tail @ ..]
            if matches!(
                tail,
                [] | ["--open"] | ["--anchor", _] | ["--open", "--anchor", _]
            ) =>
        {
            put("workspace", workspace);
            put("pane", pane);
            if let ["--open", ..] = tail {
                open_only = true;
            }
            if let [.., "--anchor", anchor] = tail {
                put("anchor", anchor);
            }
            Action::LayoutPane
        }
        ["silence", "toggle", url] => {
            put("url", url);
            Action::SilenceToggle
        }
        ["silence", "toggle", url, "--on"] => {
            args.insert("url".to_owned(), Value::String((*url).to_owned()));
            args.insert("on".to_owned(), Value::Bool(true));
            Action::SilenceToggle
        }
        ["worklist", "levels", mapping] => {
            put("mapping", mapping);
            Action::LevelMapping
        }
        ["watch", "toggle", reference] => {
            put("ref", reference);
            Action::WatchToggle
        }
        ["watch", "wake", reference] => {
            put("ref", reference);
            Action::WatchWake
        }
        [
            "prs",
            "act",
            verb @ ("ready" | "draft" | "update" | "rerun" | "no-auto"),
            reference,
            tail @ ..,
        ] => {
            put("ref", reference);
            match tail {
                [] => {}
                ["--head", head] => put("head", head),
                _ => return None,
            }
            match *verb {
                "ready" => Action::PrReady,
                "draft" => Action::PrDraft,
                "update" => Action::PrUpdate,
                "rerun" => Action::PrRerun,
                _ => Action::PrNoAuto,
            }
        }
        _ => return None,
    };
    if open_only {
        args.insert("open".to_owned(), Value::Bool(true));
    }
    argv(action, &args).ok()?;
    Some((action, args))
}

/// The fit commands the tmux hooks and the top pane run.
fn fit_from_words(words: &[String]) -> Option<(Action, Map<String, Value>)> {
    let line: Vec<&str> = words.iter().map(String::as_str).collect();
    let mut args = Map::new();
    let action = match line.as_slice() {
        ["widths"] => Action::FitWidths,
        [
            "diff",
            "panel",
            verb @ ("close" | "touch"),
            "--ws",
            workspace,
            rest @ ..,
        ] => {
            args.insert(
                "workspace".to_owned(),
                Value::String((*workspace).to_owned()),
            );
            match rest {
                [] => {}
                ["--seq", seq] => {
                    args.insert("seq".to_owned(), Value::String((*seq).to_owned()));
                }
                _ => return None,
            }
            if *verb == "close" {
                Action::DiffPanelClose
            } else {
                Action::DiffPanelTouch
            }
        }
        ["layout", "fit", pane, rows] => {
            args.insert("pane".to_owned(), Value::String((*pane).to_owned()));
            args.insert("rows".to_owned(), Value::from(rows.parse::<u64>().ok()?));
            Action::FitHeights
        }
        _ => return None,
    };
    argv(action, &args).ok()?;
    Some((action, args))
}

fn prompt_flag(args: &mut Map<String, Value>, flags: &[&str]) -> Option<()> {
    match flags {
        [] => Some(()),
        ["--prompt", text] => {
            args.insert("prompt".to_owned(), Value::String((*text).to_owned()));
            Some(())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    fn request(action: &str, args: Value) -> Request {
        Request {
            version: SCHEMA_VERSION,
            action: action.to_owned(),
            args: match args {
                Value::Object(map) => map,
                Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::String(_)
                | Value::Array(_) => Map::new(),
            },
            idempotency_key: "key-1".to_owned(),
            client_id: "gui-1".to_owned(),
            human_token: None,
            cwd: None,
            env: BTreeMap::new(),
        }
    }

    #[rstest]
    #[case("icebox", json!({"workspace": "w1"}), &["icebox", "w1"])]
    #[case("block", json!({"workspace": "w1", "on": "w2"}), &["block", "w1", "--on", "w2"])]
    #[case("block", json!({"workspace": "w1", "onPr": "acme/app#12"}), &["block", "w1", "--on-pr", "acme/app#12"])]
    #[case("add", json!({"workspace": "w1", "repo": "web"}), &["add", "web", "--ws", "w1"])]
    #[case("admin-start", json!({}), &["admin", "start"])]
    #[case("admin-start", json!({"name": "ops", "repos": ["api", "web"]}), &["admin", "start", "ops", "-r", "api", "-r", "web"])]
    #[case("local-review-clear", json!({"workspace": "w1", "since": "t1"}), &["local-review", "clear", "--ws", "w1", "--since", "t1"])]
    #[case("icebox", json!({"workspace": "w1", "prune": true, "dropWorktree": true}), &["icebox", "w1", "--prune", "--drop-worktree"])]
    #[case("thaw", json!({"workspace": "w1", "prompt": "go on"}), &["thaw", "w1", "--prompt", "go on"])]
    #[case("relaunch", json!({"workspace": "w1"}), &["relaunch", "w1", "--keep-launch"])]
    #[case("rm", json!({"workspace": "w1", "force": true}), &["rm", "w1", "--force"])]
    #[case("rm-backup", json!({"workspace": "w1", "digest": "9f2c"}), &["rm", "w1", "--backup", "9f2c"])]
    #[case("rm", json!({"workspace": "w1", "begin": true}), &["rm", "w1", "--begin"])]
    #[case("rm", json!({"workspace": "w1", "begin": true, "cause": "kill"}), &["rm", "w1", "--begin", "--cause", "kill"])]
    #[case("send", json!({"workspace": "w1", "text": "hello there"}), &["send", "w1", "hello there"])]
    #[case("send", json!({"workspace": "w1", "text": "--force"}), &["send", "w1", "--", "--force"])]
    #[case("send", json!({"workspace": "w1", "text": "hi", "notes": "[]"}), &["send", "w1", "--notes", "[]", "hi"])]
    #[case("artifact-link", json!({"workspace": "w1", "url": "https://claude.ai/artifact/abcdefgh"}), &["artifacts", "add", "--kind", "link", "--ws", "w1", "https://claude.ai/artifact/abcdefgh"])]
    #[case("proposal-decide", json!({"workspace": "w1", "id": 3, "rev": 2, "verdict": "change", "note": "-shorter"}), &["propose-ui", "decide", "3", "2", "change", "--note", "-shorter", "--ws", "w1"])]
    #[case("start", json!({"repo": "app", "id": "ENG-1"}), &["start", "app", "ENG-1"])]
    #[case("new", json!({"name": "spike", "repo": "app"}), &["new", "spike", "--repo", "app"])]
    #[case("request-approve", json!({"id": "ab12", "digest": "d1", "workspace": true}), &["request", "approve-shown", "ab12", "d1", "--workspace"])]
    #[case("request-deny", json!({"id": "ab12", "digest": "d1"}), &["request", "deny-shown", "ab12", "d1"])]
    #[case("request-stop", json!({"id": "ab12", "digest": "d1"}), &["request", "stop-shown", "ab12", "d1"])]
    #[case("request-deny", json!({"id": "ab12", "digest": "d1", "note": "-use rg"}), &["request", "deny-shown", "ab12", "d1", "--note", "-use rg"])]
    #[case("ci-rerun", json!({"repo": "app", "pr": 12, "check": "lint / config-schema"}), &["ci", "rerun", "app", "--pr", "12", "--check", "lint / config-schema"])]
    #[case("ci-rerun", json!({"repo": "app", "check": "build"}), &["ci", "rerun", "app", "--check", "build"])]
    #[case("layout-choose", json!({"layout": "wide"}), &["layout", "choose", "wide"])]
    #[case("layout-pane", json!({"workspace": "w1", "pane": "terminal"}), &["layout", "pane", "w1", "terminal"])]
    #[case("layout-pane", json!({"workspace": "w1", "pane": "diff", "open": true}), &["layout", "pane", "w1", "diff", "--open"])]
    #[case("layout-pane", json!({"workspace": "w1", "pane": "diff", "open": true, "anchor": "%12"}), &["layout", "pane", "w1", "diff", "--open", "--anchor", "%12"])]
    #[case("diff-panel-close", json!({"workspace": "w1"}), &["diff", "panel", "close", "--ws", "w1"])]
    #[case("diff-panel-touch", json!({"workspace": "w1", "seq": "3"}), &["diff", "panel", "touch", "--ws", "w1", "--seq", "3"])]
    #[case("diff-patch", json!({"workspace": "w1", "repo": "app", "kind": "stage", "patch": "--- a/f\n+++ b/f\n"}), &["diff", "patch", "w1", "app", "stage", "--patch", "--- a/f\n+++ b/f\n"])]
    #[case("model", json!({"workspace": "w1", "model": "opus"}), &["model", "w1", "opus", "--when-idle"])]
    #[case("model", json!({"workspace": "w1", "effort": "default"}), &["model", "w1", "--effort", "default", "--when-idle"])]
    #[case("model", json!({"workspace": "@root", "model": "opus"}), &["model", "@root", "opus", "--when-idle"])]
    #[case("model", json!({"workspace": "w1", "model": "default", "effort": "low"}), &["model", "w1", "default", "--effort", "low", "--when-idle"])]
    #[case("next", json!({}), &["next"])]
    #[case("armada-pause", json!({"name": "night"}), &["armada", "pause", "night"])]
    #[case("armada-rm", json!({"name": "night"}), &["armada", "rm", "night"])]
    #[case("armada-rm", json!({"name": "night", "workspaces": true}), &["armada", "rm", "night", "--workspaces"])]
    #[case("armada-rm", json!({"name": "night", "created": "17"}), &["armada", "rm", "night", "--created", "17"])]
    #[case("armada-resume", json!({"name": "night"}), &["armada", "resume", "night"])]
    #[case("armada-retry", json!({"name": "night", "item": "app#7"}), &["armada", "retry", "night", "app#7"])]
    #[case("armada-focus", json!({"name": "night", "item": "app#7"}), &["armada", "focus", "night", "app#7"])]
    #[case("armada-focus", json!({"name": "night"}), &["armada", "focus", "night"])]
    #[case("armada-priority", json!({"name": "night", "priority": "1"}), &["armada", "priority", "night", "1"])]
    #[case("silence-toggle", json!({"url": "https://github.com/acme/app/issues/1"}), &["silence", "toggle", "https://github.com/acme/app/issues/1"])]
    #[case("silence-toggle", json!({"url": "https://github.com/acme/app/issues/1", "on": true}), &["silence", "toggle", "https://github.com/acme/app/issues/1", "--on"])]
    #[case("guess-decide", json!({"blocked": "app#1", "blocker": "ENG-2", "verdict": "link"}), &["worklist", "guess", "app#1", "ENG-2", "link"])]
    #[case("level-mapping", json!({"mapping": "{}"}), &["worklist", "levels", "{}"])]
    #[case("guess-decide", json!({"blocked": "app#1", "blocker": "app#2", "verdict": "link", "blockedUrl": "u/1", "blockerUrl": "u/2"}), &["worklist", "guess", "app#1", "app#2", "link", "u/1", "u/2"])]
    #[case("ship-request", json!({"workspace": "w1"}), &["ship-request", "w1"])]
    #[case("inbox-retry", json!({"workspace": "w1", "id": "check-results-1"}), &["inbox-retry", "w1", "check-results-1"])]
    #[case("inbox-retry", json!({"workspace": "w1", "id": "x".repeat(300)}), &["inbox-retry", "w1", &"x".repeat(300)])]
    #[case("fix-main", json!({"repo": "web"}), &["start", "web", "--fix-main"])]
    #[case("finished-restart", json!({"workspace": "gh-app-1", "at": "42"}), &["restart", "gh-app-1", "--at", "42"])]
    #[case("agent-stop", json!({"workspace": "w1"}), &["agent-stop", "w1"])]
    #[case("review-approve", json!({"workspace": "w1", "since": "2026-12-01T10:00:00Z"}), &["review", "approve", "w1", "2026-12-01T10:00:00Z"])]
    #[case("review-send", json!({"workspace": "w1", "event": "comment", "at": "t"}), &["review", "post", "--ws", "w1", "--at", "t"])]
    #[case("review-send", json!({"workspace": "w1", "event": "request-changes", "at": "t", "force": true}), &["review", "post", "--request-changes", "--ws", "w1", "--at", "t", "--force"])]
    #[case("review-send", json!({"workspace": "w1", "event": "approve", "at": "t", "force": false}), &["review", "approve", "--ws", "w1", "--at", "t"])]
    #[case("review-dismiss", json!({"workspace": "w1"}), &["review", "dismiss", "--ws", "w1"])]
    #[case("review-toggle", json!({"workspace": "w1", "id": "3", "keep": false, "at": "2026-12-01T10:00:00Z"}), &["review", "toggle", "3", "--drop", "--ws", "w1", "--at", "2026-12-01T10:00:00Z"])]
    #[case("review-toggle", json!({"workspace": "w1", "id": "all", "keep": true, "at": "2026-12-01T10:00:00Z"}), &["review", "toggle", "all", "--keep", "--ws", "w1", "--at", "2026-12-01T10:00:00Z"])]
    #[case("review-ask", json!({"workspace": "w1", "question": "-why?"}), &["review", "ask", "--ws", "w1", "--", "-why?"])]
    #[case("review-ask", json!({"workspace": "w1", "question": "why", "file": "a b.rs", "line": 3}), &["review", "ask", "--ws", "w1", "--file", "a b.rs", "--line", "3", "--", "why"])]
    #[case("review-draft", json!({"workspace": "w1", "file": "a.rs", "line": 3, "left": true, "body": "-why"}), &["review", "draft", "--ws", "w1", "--file", "a.rs", "--line", "3", "--left", "--body", "-why"])]
    #[case("review-draft", json!({"workspace": "w1", "id": 2, "discard": true}), &["review", "draft", "2", "--ws", "w1", "--discard"])]
    #[case("review-summary", json!({"workspace": "w1", "write": true}), &["review", "summary", "--ws", "w1", "--write"])]
    #[case("review-summary", json!({"workspace": "w1", "body": ""}), &["review", "summary", "--ws", "w1", "--body", ""])]
    #[case("review-send", json!({"workspace": "w1", "event": "comment", "at": "t", "rev": 4}), &["review", "post", "--ws", "w1", "--at", "t", "--rev", "4"])]
    #[case("fit-heights", json!({"pane": "%7", "rows": 12}), &["layout", "fit", "%7", "12"])]
    #[case("fit-widths", json!({}), &["widths"])]
    #[case("check-move", json!({"id": "000000000000001-2.json", "to": "top"}), &["check-queue", "move", "000000000000001-2.json", "top"])]
    #[case("check-kill", json!({"id": "000000000000001-2.json"}), &["check-queue", "kill", "000000000000001-2.json"])]
    #[case("check-again", json!({"ws": "w1", "command": "overbridge check app --quiet -- make test -p a"}), &["check", "app", "--ws", "w1", "--quiet", "--", "make", "test", "-p", "a"])]
    #[case("proposal-apply", json!({"id": "p1", "digest": "d1"}), &["guard", "apply-shown", "p1", "d1"])]
    #[case("proposal-reject", json!({"id": "p1", "digest": "d1"}), &["guard", "reject-shown", "p1", "d1"])]
    #[case("app-start", json!({"workspace": "w1", "id": "web"}), &["app", "web", "start", "--ws", "w1"])]
    #[case("app-stop", json!({"workspace": "w1", "id": "web", "repo": "app"}), &["app", "web", "stop", "--ws", "w1", "--repo", "app"])]
    #[case("app-restart", json!({"workspace": "w1", "id": "web", "repo": "app"}), &["app", "web", "restart", "--ws", "w1", "--repo", "app"])]
    #[case("button-run", json!({"workspace": "w1", "repo": "app", "id": "deploy"}), &["top", "run", "deploy", "--ws", "w1", "--repo", "app"])]
    #[case("binding-run", json!({"key": "N", "digest": "d1", "id": "12", "url": "https://x.test/12", "repo": "acme/app", "text": "-v"}), &["binding-run", "N", "d1", "12", "https://x.test/12", "acme/app", "", "-v"])]
    #[case("binding-run", json!({"key": "-", "digest": "d1", "id": "12", "repos": "app,lib"}), &["binding-run", "-", "d1", "12", "", "", "app,lib"])]
    #[case("binding-run", json!({"key": "alt-g", "digest": "d1", "ws": "w1"}), &["binding-run", "alt-g", "d1", "w1", "", "", ""])]
    #[case("binding-run", json!({"key": "ctrl-alt-g", "digest": "d1"}), &["binding-run", "ctrl-alt-g", "d1", "", "", "", ""])]
    #[case("watch-toggle", json!({"ref": "acme/app#12"}), &["watch", "toggle", "acme/app#12"])]
    #[case("pr-ready", json!({"ref": "acme/app#12", "head": "abc123"}), &["prs", "act", "ready", "acme/app#12", "--head", "abc123"])]
    #[case("pr-update", json!({"ref": "acme/app#12", "head": "abc123"}), &["prs", "act", "update", "acme/app#12", "--head", "abc123"])]
    #[case("pr-rerun", json!({"ref": "acme/app#12", "head": "abc123"}), &["prs", "act", "rerun", "acme/app#12", "--head", "abc123"])]
    #[case("pr-auto", json!({"ref": "acme/app#12", "head": "abc123"}), &["prs", "act", "auto", "acme/app#12", "--head", "abc123"])]
    #[case("pr-no-auto", json!({"ref": "acme/app#12"}), &["prs", "act", "no-auto", "acme/app#12"])]
    #[case("watch-wake", json!({"ref": "acme/app#12"}), &["watch", "wake", "acme/app#12"])]
    #[case("proposal-decide", json!({"workspace": "w1", "id": 3, "rev": 2, "verdict": "approve"}), &["propose-ui", "decide", "3", "2", "approve", "--ws", "w1"])]
    #[case("proposal-decide", json!({"workspace": "w1", "id": 3, "rev": 2, "verdict": "change", "note": "shorter"}), &["propose-ui", "decide", "3", "2", "change", "--note", "shorter", "--ws", "w1"])]
    #[case("proposal-decide", json!({"workspace": "w1", "id": 3, "rev": 2, "verdict": "deny", "note": "line 2: why"}), &["propose-ui", "decide", "3", "2", "deny", "--note", "line 2: why", "--ws", "w1"])]
    #[case("proposal-decide", json!({"workspace": "w1", "id": 3, "rev": 2, "verdict": "edit"}), &["propose-ui", "decide", "3", "2", "edit", "--ws", "w1"])]
    #[case("proposal-decide", json!({"workspace": "w1", "id": 3, "rev": 2, "verdict": "rewrite", "note": "fixed"}), &["propose-ui", "decide", "3", "2", "rewrite", "--note", "fixed", "--ws", "w1"])]
    #[case("pr-draft", json!({"ref": "acme/app#12"}), &["prs", "act", "draft", "acme/app#12"])]
    #[case("thread-reply", json!({"thread": "PRRT_a1", "body": "- done"}), &["thread-reply", "PRRT_a1", "- done"])]
    #[case("pending-comment", json!({"repo": "o/r", "number": 7, "file": "a.rs", "line": 3, "body": "-why"}), &["pending-comment", r#"{"repo":"o/r","number":7,"file":"a.rs","line":3,"body":"-why"}"#])]
    #[case("pending-submit", json!({"repo": "o/r", "number": 7, "event": "approve", "body": ""}), &["pending-submit", "o/r", "7", "APPROVE", ""])]
    #[case("thread-resolve", json!({"thread": "PRRT_a1"}), &["thread-resolve", "PRRT_a1"])]
    #[case("finding-decide", json!({"workspace": "w1", "id": "a1", "outcome": "dismissed"}), &["finding-decide", "w1", "a1", "dismissed"])]
    #[case("finding-decide", json!({"workspace": "w1", "id": "finding 1", "outcome": "actioned"}), &["finding-decide", "w1", "finding 1", "actioned"])]
    #[case("settings-save", json!({"changes": r#"[{"key":"max-workspaces","value":4}]"#}), &["settings-save", r#"[{"key":"max-workspaces","value":4}]"#])]
    #[case("override", json!({"workspace": "w1", "key": "agent.pr-open", "value": "draft"}), &["override", "set", "w1", "agent.pr-open", "draft"])]
    #[case("override", json!({"workspace": "w1", "key": "agent.pr-open"}), &["override", "reset", "w1", "agent.pr-open"])]
    #[case("repo-add", json!({"name": "web", "url": "git@github.com:o/web.git"}), &["repo", "add", "web", "git@github.com:o/web.git"])]
    #[case("pr-merge", json!({"ref": "acme/app#12", "head": "abc123"}), &["prs", "act", "merge", "acme/app#12", "--head", "abc123"])]
    #[case("loop-start", json!({"items": ["app#1", "app#2"], "atOnce": 2}), &["armada", "loop", "app#1", "app#2", "--at-once", "2"])]
    #[case("loop-stop", json!({}), &["armada", "pause", "loop"])]
    fn an_action_is_one_command_line(
        #[case] name: &str,
        #[case] args: Value,
        #[case] want: &[&str],
    ) {
        let mut item = request(name, args.clone());
        item.human_token = Some("secret".to_owned());
        let action = refuse(&item).unwrap();
        assert_eq!(argv(action, args.as_object().unwrap()).unwrap(), want);
    }

    #[rstest]
    #[case("icebox", json!({"workspace": "--force"}), 400)]
    #[case("icebox", json!({"workspace": "a b"}), 400)]
    #[case("icebox", json!({}), 400)]
    #[case("relaunch", json!({"workspace": "w1", "force": true}), 400)]
    #[case("icebox", json!({"workspace": "w1", "prune": "yes"}), 400)]
    #[case("icebox", json!({"workspace": "w1", "frce": true}), 400)]
    #[case("rm", json!({"workspace": "w1", "begin": true, "force": true}), 400)]
    #[case("rm", json!({"workspace": "w1", "begin": true, "cause": "merged"}), 400)]
    #[case("rm", json!({"workspace": "w1", "cause": "kill"}), 400)]
    #[case("rm-backup", json!({"workspace": "w1"}), 400)]
    #[case("rm-backup", json!({"workspace": "w1", "digest": "--force"}), 400)]
    #[case("send", json!({"workspace": "w1", "text": ""}), 400)]
    #[case("proposal-decide", json!({"workspace": "w1", "id": 3, "rev": 2, "verdict": "change", "note": "  "}), 400)]
    #[case("approve", json!({}), 400)]
    #[case("proposal-decide", json!({"workspace": "w1", "id": 3, "rev": 2, "verdict": "merge"}), 400)]
    #[case("proposal-decide", json!({"workspace": "w1", "id": 3, "rev": 2, "verdict": "edit", "note": "x"}), 400)]
    #[case("proposal-decide", json!({"workspace": "w1", "id": 3, "rev": 2, "verdict": "change"}), 400)]
    #[case("proposal-decide", json!({"workspace": "w1", "id": 3, "rev": 2, "verdict": "rewrite"}), 400)]
    #[case("proposal-decide", json!({"workspace": "w1", "id": "3", "rev": 2, "verdict": "deny"}), 400)]
    #[case("button-run", json!({"workspace": "w1", "repo": "app", "id": "--all"}), 400)]
    #[case("button-run", json!({"workspace": "w1", "id": "deploy"}), 400)]
    #[case("button-run", json!({"workspace": "w1", "repo": "app", "id": "deploy", "run": "rm -rf /"}), 400)]
    #[case("binding-run", json!({"key": "NN", "digest": "d1", "id": "12", "url": "u", "repo": "app"}), 400)]
    #[case("binding-run", json!({"key": "N", "digest": "d1", "id": "--all", "url": "u", "repo": "app"}), 400)]
    #[case("binding-run", json!({"key": "N", "digest": "d1", "id": "12", "url": "u", "repo": "app", "run": "rm -rf /"}), 400)]
    #[case("thread-reply", json!({"thread": "PRRT_a1", "body": " "}), 400)]
    #[case("thread-reply", json!({"thread": "--all", "body": "x"}), 400)]
    #[case("thread-resolve", json!({"thread": "PRRT_a1", "body": "x"}), 400)]
    #[case("thread-resolve", json!({"thread": "PRRT_a1"}), 403)]
    #[case("finding-decide", json!({"workspace": "w1", "id": "a1", "outcome": "fixed"}), 400)]
    #[case("finding-decide", json!({"workspace": "w1", "id": "a1", "outcome": "actioned"}), 403)]
    #[case("pending-comment", json!({"repo": "r", "number": 7, "file": "a", "line": 1, "body": "x"}), 400)]
    #[case("pending-comment", json!({"repo": "o/r", "number": 7, "discard": true}), 400)]
    #[case("pending-comment", json!({"repo": "o/r", "number": 7, "id": "C1"}), 400)]
    #[case("pending-comment", json!({"repo": "o/r", "number": 7, "id": "C1", "discard": true}), 403)]
    #[case("pending-submit", json!({"repo": "o/r", "number": 7, "event": "merge", "body": ""}), 400)]
    #[case("pending-submit", json!({"repo": "o/r", "number": 7, "event": "comment", "body": ""}), 403)]
    #[case("settings-save", json!({"changes": "[]"}), 400)]
    #[case("settings-save", json!({"changes": "{}"}), 400)]
    #[case("settings-save", json!({"changes": r#"[{"key":"a"}]"#}), 403)]
    #[case("override", json!({"workspace": "w1", "key": "agent.pr-open", "value": "draft"}), 403)]
    #[case("repo-add", json!({"name": "web", "url": "--upload-pack=x"}), 400)]
    #[case("repo-add", json!({"name": "web"}), 400)]
    #[case("repo-add", json!({"name": "web", "url": "git@h:o/r"}), 403)]
    #[case("watch-toggle", json!({"ref": "acme/app"}), 400)]
    #[case("watch-toggle", json!({"ref": "--x/app#1"}), 400)]
    #[case("watch-toggle", json!({"ref": "acme/-app#1"}), 400)]
    #[case("watch-toggle", json!({"ref": "acme/..#1"}), 400)]
    #[case("pr-ready", json!({"ref": "acme/app#1", "head": "xyz"}), 400)]
    #[case("pr-draft", json!({"ref": "acme/app#1", "head": "xyz"}), 400)]
    #[case("app-start", json!({"workspace": "w1"}), 400)]
    #[case("layout-choose", json!({"layout": "huge"}), 400)]
    #[case("layout-pane", json!({"workspace": "w1", "pane": "top"}), 400)]
    #[case("layout-pane", json!({"workspace": "w1", "pane": "diff", "anchor": "main"}), 400)]
    #[case("layout-pane", json!({"workspace": "w1", "pane": "diff", "anchor": "%"}), 400)]
    #[case("layout-pane", json!({"workspace": "w1"}), 400)]
    #[case("model", json!({"workspace": "w1"}), 400)]
    #[case("model", json!({"workspace": "w1", "model": "--force"}), 400)]
    #[case("fit-heights", json!({"pane": "top", "rows": 3}), 400)]
    #[case("fit-heights", json!({"pane": "%7", "rows": "3"}), 400)]
    #[case("fit-widths", json!({"rows": 3}), 400)]
    #[case("diff-panel-close", json!({"workspace": "-x"}), 400)]
    #[case("review-ask", json!({"workspace": "w1", "question": " "}), 400)]
    #[case("review-ask", json!({"workspace": "w1", "question": "why", "line": "3"}), 400)]
    #[case("review-toggle", json!({"workspace": "w1", "id": "1", "at": "t"}), 400)]
    #[case("review-send", json!({"workspace": "w1", "event": "merge", "at": "t"}), 400)]
    #[case("review-send", json!({"workspace": "w1", "event": "comment"}), 400)]
    #[case("review-dismiss", json!({"workspace": "--all"}), 400)]
    #[case("review-draft", json!({"workspace": "w1", "id": "2"}), 400)]
    #[case("review-summary", json!({"workspace": "w1"}), 400)]
    #[case("review-toggle", json!({"workspace": "w1", "id": "--all", "keep": true, "at": "t"}), 400)]
    #[case("diff-patch", json!({"workspace": "w1", "repo": "app", "kind": "squash", "patch": "x"}), 400)]
    #[case("diff-patch", json!({"workspace": "w1", "repo": "app", "kind": "stage", "patch": ""}), 400)]
    #[case("diff-patch", json!({"workspace": "w1", "repo": "-x", "kind": "stage", "patch": "x"}), 400)]
    #[case("diff-patch", json!({"workspace": "w1", "repo": "app", "kind": "stage"}), 400)]
    #[case("layout-choose", json!({}), 400)]
    #[case("check-again", json!({"ws": "w1", "command": "make test"}), 400)]
    #[case("check-again", json!({"ws": "w1", "command": "overbridge check app -- sh -c 'a; b'"}), 400)]
    #[case("check-again", json!({"ws": "w1", "command": "overbridge check app && rm x"}), 400)]
    #[case("check-again", json!({"ws": "w1", "command": "overbridge check app --ws w2 -- ls"}), 400)]
    #[case("check-again", json!({"ws": "w1", "command": "overbridge check --warm"}), 400)]
    #[case("check-again", json!({"ws": "--all", "command": "overbridge check app -- ls"}), 400)]
    #[case("next", json!({"workspace": "w1"}), 400)]
    #[case("armada-pause", json!({}), 400)]
    #[case("armada-resume", json!({"name": "--all"}), 400)]
    #[case("armada-retry", json!({"name": "night"}), 400)]
    #[case("armada-focus", json!({}), 400)]
    #[case("armada-priority", json!({"name": "night"}), 400)]
    #[case("armada-focus", json!({"name": "night", "item": "--all"}), 400)]
    #[case("silence-toggle", json!({}), 400)]
    #[case("silence-toggle", json!({"url": "--all"}), 400)]
    #[case("guess-decide", json!({"blocked": "app#1", "verdict": "link"}), 400)]
    #[case("level-mapping", json!({}), 400)]
    #[case("guess-decide", json!({"blocked": "app#1", "blocker": "app#2", "verdict": "link", "blockedUrl": "u"}), 400)]
    #[case("guess-decide", json!({"blocked": "app#1", "blocker": "app#2", "verdict": "maybe"}), 400)]
    #[case("loop-start", json!({"items": [], "atOnce": 1}), 400)]
    #[case("loop-start", json!({"items": ["--all#1"], "atOnce": 1}), 400)]
    #[case("loop-start", json!({"items": ["app#1"], "atOnce": 4}), 400)]
    #[case("ci-rerun", json!({"repo": "app"}), 400)]
    #[case("ci-rerun", json!({"repo": "app", "check": "--all"}), 400)]
    #[case("ci-rerun", json!({"repo": "app", "check": "x", "pr": "12"}), 400)]
    #[case("ci-rerun", json!({"repo": "app", "check": "x", "pr": 0}), 400)]
    fn bad_requests_are_refused(#[case] name: &str, #[case] args: Value, #[case] status: u16) {
        assert_eq!(refuse(&request(name, args)).unwrap_err().status, status);
    }

    #[rstest]
    #[case(&["icebox", "w1"], true)]
    #[case(&["icebox", "w1", "--prune", "--drop-worktree"], true)]
    #[case(&["thaw", "w1", "--prompt", "go on"], true)]
    #[case(&["rm", "w1", "--force"], true)]
    #[case(&["rm", "w1", "--backup", "9f2c"], true)]
    #[case(&["rm", "w1", "--begin"], true)]
    #[case(&["rm", "w1", "--begin", "--cause", "kill"], true)]
    #[case(&["rm", "w1", "--cause", "kill", "--begin"], true)]
    #[case(&["rm", "w1", "--begin", "--cause", "merged"], false)]
    #[case(&["rm", "w1", "--cause", "kill"], false)]
    #[case(&["send", "w1", "hello there"], true)]
    #[case(&["start", "app", "ENG-1", "--prompt", "x"], true)]
    #[case(&["start", "app", "--task", "slug"], false)]
    #[case(&["start", "app", "--fix-main"], false)]
    #[case(&["icebox", "w1", "--bogus"], false)]
    #[case(&["icebox"], false)]
    #[case(&["rm", "--force"], false)]
    #[case(&["send", "w1"], false)]
    #[case(&["app", "web", "start", "--ws", "w1"], true)]
    #[case(&["app", "web", "stop", "--ws", "w1", "--repo", "app"], true)]
    #[case(&["app", "web", "restart", "--ws", "w1"], true)]
    #[case(&["top", "run", "deploy", "--ws", "w1", "--repo", "app"], false)]
    #[case(&["watch", "toggle", "acme/app#12"], true)]
    #[case(&["watch", "wake", "acme/app#12"], true)]
    #[case(&["prs", "act", "update", "acme/app#12", "--head", "abc123"], true)]
    #[case(&["prs", "act", "rerun", "acme/app#12", "--head", "abc123"], true)]
    #[case(&["prs", "act", "no-auto", "acme/app#12"], true)]
    #[case(&["prs", "act", "auto", "acme/app#12", "--head", "abc123"], false)]
    #[case(&["prs", "act", "ready", "acme/app#12", "--head", "abc123"], true)]
    #[case(&["prs", "act", "draft", "acme/app#12"], true)]
    #[case(&["prs", "act", "merge", "acme/app#12"], false)]
    #[case(&["watch", "toggle", "acme/app"], false)]
    #[case(&["app", "web", "start"], false)]
    #[case(&["status"], false)]
    #[case(&["layout", "pane", "w1", "diff"], true)]
    #[case(&["layout", "pane", "w1", "diff", "--open"], true)]
    #[case(&["layout", "pane", "w1", "diff", "--open", "--anchor", "%12"], true)]
    #[case(&["next"], true)]
    #[case(&["silence", "toggle", "https://github.com/acme/app/issues/1"], true)]
    #[case(&["silence", "refresh"], false)]
    #[case(&["next", "w1"], false)]
    #[case(&["layout", "pane", "w1", "top"], false)]
    #[case(&["widths"], true)]
    #[case(&["widths", "x"], false)]
    #[case(&["layout", "fit", "%7", "12"], true)]
    #[case(&["layout", "fit", "%7", "tall"], false)]
    #[case(&["diff", "patch", "w1", "app", "stage", "--patch", "x"], false)]
    #[case(&["block", "w1", "--on", "w2"], false)]
    #[case(&["add", "web", "--ws", "w1"], false)]
    #[case(&["admin", "start"], false)]
    #[case(&["local-review", "clear", "--ws", "w1"], false)]
    fn a_command_line_round_trips_to_the_same_words(
        #[case] words: &[&str],
        #[case] forwards: bool,
    ) {
        let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        let Some((action, args)) = from_words(&words) else {
            assert!(!forwards, "{words:?} should forward");
            return;
        };
        assert!(forwards, "{words:?} should not forward");
        let mut again = argv(action, &args).unwrap();
        // flag order is the wire order, so compare as sets of words
        again.sort();
        let mut want = words;
        want.sort();
        assert_eq!(again, want);
    }

    #[rstest]
    #[case("block", json!({"workspace": "w1"}), 400)]
    #[case("block", json!({"workspace": "w1", "on": "w2", "onPr": "a/b#1"}), 400)]
    #[case("add", json!({"workspace": "w1", "repo": "--ws"}), 400)]
    #[case("admin-start", json!({"name": "-r"}), 400)]
    #[case("admin-start", json!({"repos": "web"}), 400)]
    #[case("block", json!({"workspace": "w1", "on": "w2"}), 403)]
    #[case("add", json!({"workspace": "w1", "repo": "web"}), 403)]
    #[case("admin-start", json!({}), 403)]
    #[case("local-review-clear", json!({"workspace": "w1"}), 400)]
    #[case("local-review-clear", json!({"workspace": "w1", "since": "t1"}), 403)]
    fn a_bad_or_unsigned_workspace_decision_is_refused(
        #[case] action: &str,
        #[case] args: Value,
        #[case] status: u16,
    ) {
        assert_eq!(refuse(&request(action, args)).unwrap_err().status, status);
    }

    #[test]
    fn another_schema_version_is_a_409_naming_both() {
        let mut item = request("thaw", json!({"workspace": "w1"}));
        item.version = 2;
        assert_eq!(
            refuse(&item).unwrap_err(),
            Refusal {
                status: 409,
                error: "action schema version mismatch: server 1, client 2".to_owned()
            }
        );
    }

    #[rstest]
    #[case(None, 403)]
    #[case(Some(""), 403)]
    #[case(Some("secret"), 0)]
    fn a_human_action_needs_the_token(#[case] token: Option<&str>, #[case] status: u16) {
        let mut item = request("request-deny", json!({"id": "ab12", "digest": "d1"}));
        item.human_token = token.map(str::to_owned);
        assert_eq!(
            refuse(&item).map_or_else(|refusal| refusal.status, |_| 0),
            status
        );
    }

    #[test]
    fn a_human_action_is_never_forwarded_from_words() {
        let words = ["request-deny", "ab12", "d1"].map(str::to_owned);
        assert_eq!(from_words(&words), None);
        assert_eq!(from_words(&["ship-request", "w1"].map(str::to_owned)), None);
    }

    #[rstest]
    #[case(Some("/ws/app"), &[("OVERBRIDGE_NAME", "w1")], 0)]
    #[case(None, &[], 0)]
    #[case(Some("app"), &[], 400)]
    #[case(Some("/ws/a\nb"), &[], 400)]
    #[case(None, &[("PATH", "/tmp/evil")], 400)]
    #[case(None, &[("OVERBRIDGE_NAME", "")], 400)]
    fn the_callers_folder_and_identity_are_plain_and_named(
        #[case] cwd: Option<&str>,
        #[case] env: &[(&str, &str)],
        #[case] status: u16,
    ) {
        let mut item = request("thaw", json!({"workspace": "w1"}));
        item.cwd = cwd.map(str::to_owned);
        item.env = env
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        assert_eq!(
            refuse(&item).map_or_else(|refusal| refusal.status, |_| 0),
            status
        );
    }

    #[test]
    fn a_request_needs_a_key_and_a_client() {
        let mut item = request("thaw", json!({"workspace": "w1"}));
        item.client_id = String::new();
        assert_eq!(refuse(&item).unwrap_err().status, 400);
    }
}
