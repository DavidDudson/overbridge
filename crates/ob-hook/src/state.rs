//! The agent state file: what state each event records, writing it and reading it back.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::SystemTime;

use ob_fs::write_atomic;
use ob_shellview::js::{self, group};
use regress::Regex;
use serde_json::{Map, Value};

use crate::session::continuing_end;
use crate::util::{is_tool_name, plain_dir, str_field};

/// What a workspace's agent is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Empty,
    Idle,
    Busy,
    Done,
    Waiting,
    /// The turn failed because the Claude login no longer works.
    Login,
    End,
}

impl State {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Idle => "idle",
            Self::Busy => "busy",
            Self::Done => "done",
            Self::Waiting => "waiting",
            Self::Login => "login",
            Self::End => "end",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [
            Self::Empty,
            Self::Idle,
            Self::Busy,
            Self::Done,
            Self::Waiting,
            Self::Login,
            Self::End,
        ]
        .into_iter()
        .find(|known| known.as_str() == text)
    }

    /// `STALE_MS`: an older state is dropped; `end` never goes stale.
    const fn stale_ms(self) -> Option<u64> {
        match self {
            Self::Busy => Some(10 * 60_000),
            Self::Login | Self::End => None,
            Self::Empty | Self::Idle | Self::Done | Self::Waiting => Some(24 * 3_600_000),
        }
    }
}

/// An unchanged state is not rewritten more often than this.
const REWRITE_MS: u64 = 2_000;

/// A subagent marker older than this is a leak and no longer counts as running.
const SUBAGENT_MAX_MS: u64 = 6 * 3_600_000;

/// Notification types that block Claude until the user answers.
const BLOCKING: &[&str] = &["permission_prompt", "elicitation_dialog"];

static PERMISSION_TOOL: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"permission to use (\S+?)\.?$", "i"));

pub(crate) fn agent_file(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.json"))
}

/// Whether a notification means Claude is blocked on the user; a Claude too old to send a type is judged by its message.
pub(crate) fn is_blocking(kind: Option<&str>, message: Option<&str>) -> bool {
    kind.map_or_else(
        || {
            !message
                .is_some_and(|text| text.to_ascii_lowercase().contains("waiting for your input"))
        },
        |kind| BLOCKING.contains(&kind),
    )
}

/// Whether Esc ended the main agent's question, reported as its call failing.
fn interrupted_question(input: &Value) -> bool {
    input.get("is_interrupt").and_then(Value::as_bool) == Some(true)
        && str_field(input, "tool_name") == Some(QUESTION_TOOL)
        && str_field(input, "agent_id").is_none()
}

/// The state `event` records given the session's current state; `None` leaves the file alone.
pub(crate) fn next_state(event: &str, input: &Value, current: Option<State>) -> Option<State> {
    let source = str_field(input, "source");

    match event {
        "SessionStart" => Some(if matches!(source, Some("resume" | "compact")) {
            State::Idle
        } else {
            State::Empty
        }),
        "StopFailure" => {
            (str_field(input, "error") == Some("authentication_failed")).then_some(State::Login)
        }
        "Notification" if str_field(input, "notification_type") == Some("auth_success") => {
            (current == Some(State::Login)).then_some(State::Idle)
        }
        "Notification" => {
            let blocking = is_blocking(
                str_field(input, "notification_type"),
                str_field(input, "message"),
            );

            (current != Some(State::Empty) && blocking).then_some(State::Waiting)
        }
        "PreToolUse" => (current != Some(State::Waiting)).then_some(State::Busy),
        "PostToolUseFailure" if interrupted_question(input) => Some(State::Idle),
        "UserPromptSubmit" | "PostToolUse" | "PostToolUseFailure" => Some(State::Busy),
        "Stop" => Some(State::Done),
        // Esc closes the dialog; a subagent's interrupt leaves the main agent's open
        "Interrupt" => (current == Some(State::Waiting) && str_field(input, "agent_id").is_none())
            .then_some(State::Idle),
        "SessionEnd" => (!continuing_end(str_field(input, "reason"))).then_some(State::End),
        "PermissionRequest" => Some(State::Waiting),
        _ => None,
    }
}

/// The one prompt other calls finish beside. A rejected plan fires no hook, so it must not be held open.
const QUESTION_TOOL: &str = "AskUserQuestion";

/// The question `ws` waits on the user to answer, if any.
pub(crate) fn open_question(meta: &Path, ws: &str, now: u64) -> Option<String> {
    if read_state(meta, ws, now) != Some(State::Waiting) {
        return None;
    }

    let raw: Value = serde_json::from_slice(&fs::read(agent_file(meta, ws)).ok()?).ok()?;

    str_field(&raw, "tool")
        .filter(|tool| *tool == QUESTION_TOOL)
        .map(str::to_owned)
}

/// The tool a permission prompt names: the payload's own, else the one in the message.
pub(crate) fn waiting_tool(input: &Value) -> Option<String> {
    let message = str_field(input, "message").unwrap_or("");
    let named = PERMISSION_TOOL
        .find(message)
        .and_then(|found| group(&found, message, 1))
        .map(str::to_owned);

    [str_field(input, "tool_name").map(str::to_owned), named]
        .into_iter()
        .flatten()
        .find(|tool| is_tool_name(tool))
}

/// What a write changes about the card besides its state.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Activity<'a> {
    pub goal: Option<&'a Goal>,
    pub action: Option<&'a Call>,
    /// Background shells of the session (a finished turn only).
    pub bg: &'a [u32],
    /// Why the session ended (an `End` only).
    pub end_reason: Option<&'a str>,
    /// The tool the card is waiting on.
    pub tool: Option<&'a str>,
}

/// What a hook event does to the card's goal: a prompt sets the one it states or clears it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Goal {
    Set(String),
    Clear,
}

/// What a hook event does to the card's running call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Call {
    /// Show this call, running since `since`.
    Set { label: String, since: u64 },
    /// No call to show.
    Clear,
}

impl Call {
    fn of(shown: Option<(String, u64)>) -> Self {
        shown.map_or(Self::Clear, |(label, since)| Self::Set { label, since })
    }
}

/// What an event changes about the card's call, `shown` being what the open calls now show; `None` keeps it.
pub(crate) fn activity_action(event: &str, shown: Option<(String, u64)>) -> Option<Call> {
    match event {
        "PreToolUse" | "UserPromptSubmit" | "PostToolUse" | "PostToolUseFailure" => {
            Some(Call::of(shown))
        }
        // a subagent still waiting on a check outlives the main agent's turn
        "Stop" => shown
            .filter(|(label, _)| label.starts_with("checking:"))
            .map(|shown| Call::of(Some(shown))),
        _ => None,
    }
}

/// Rewrite only the call of the card of `ws`, for an event that leaves its state alone.
pub(crate) fn set_action(
    meta: &Path,
    ws: &str,
    shown: Option<(String, u64)>,
) -> std::io::Result<()> {
    let file = agent_file(meta, ws);
    let Ok(Value::Object(mut record)) = serde_json::from_slice(&fs::read(&file)?) else {
        return Ok(());
    };
    let before = record.clone();

    if let Some((label, since)) = shown {
        record.insert("action".into(), label.into());
        record.insert("actionSince".into(), since.into());
    } else {
        record.shift_remove("action");
        record.shift_remove("actionSince");
    }

    if record == before {
        return Ok(());
    }

    write_atomic(&file, Value::Object(record).to_string().as_bytes()).map_err(std::io::Error::other)
}

/// The ids of the subagents of `ws` still running, as their markers are named.
pub(crate) fn subagent_ids(meta: &Path, ws: &str, now: u64) -> Vec<String> {
    let dir = meta.join("agent").join(format!("{ws}.sub"));
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    entries
        .flatten()
        .filter(|entry| {
            entry
                .metadata()
                .and_then(|modified_meta| modified_meta.modified())
                .ok()
                .and_then(|modified_at| modified_at.duration_since(SystemTime::UNIX_EPOCH).ok())
                .and_then(|duration| u64::try_from(duration.as_millis()).ok())
                .is_some_and(|modified| now.saturating_sub(modified) < SUBAGENT_MAX_MS)
        })
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

fn number(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

pub(crate) fn subagents_running(meta: &Path, ws: &str, now: u64) -> bool {
    !subagent_ids(meta, ws, now).is_empty()
}

/// `None` when there is no state for `ws` or it is stale or unreadable; ignores `done` and `bg`.
pub(crate) fn read_state(meta: &Path, ws: &str, now: u64) -> Option<State> {
    let raw: Value = serde_json::from_slice(&fs::read(agent_file(meta, ws)).ok()?).ok()?;
    let state = State::parse(raw.get("state")?.as_str()?)?;
    let at = number(&raw, "at");

    match (at, state.stale_ms()) {
        (Some(at), Some(limit)) if now.saturating_sub(at) > limit => {
            (state == State::Busy && subagents_running(meta, ws, now)).then_some(state)
        }
        _ => Some(state),
    }
}

/// The new activity of a write: the old goal and call, kept or replaced.
struct Kept {
    goal: Option<String>,
    action: Option<String>,
    action_since: Option<u64>,
}

/// What the agent file held before a write: its goal and call, and whether it already recorded the state being written.
struct Prior {
    same_state: bool,
    at: u64,
    since: Option<u64>,
    bg: bool,
    tool: Option<String>,
    goal: Option<String>,
    action: Option<String>,
    action_since: Option<u64>,
}

impl Prior {
    fn read(file: &Path, state: State) -> Self {
        let old: Option<Value> = fs::read(file)
            .ok()
            .and_then(|block| serde_json::from_slice(&block).ok())
            .filter(Value::is_object);
        let same = old
            .as_ref()
            .filter(|old| old.get("state").and_then(Value::as_str) == Some(state.as_str()));
        let at = same.and_then(|old| number(old, "at")).unwrap_or(0);

        Self {
            same_state: same.is_some(),
            at,
            since: same.map(|old| number(old, "since").unwrap_or(at)),
            bg: same.is_some_and(|old| {
                old.get("bg")
                    .and_then(Value::as_array)
                    .is_some_and(|background| !background.is_empty())
            }),
            tool: same
                .and_then(|old| str_field(old, "tool"))
                .map(str::to_owned),
            goal: old
                .as_ref()
                .and_then(|old| str_field(old, "goal"))
                .map(str::to_owned),
            action: old
                .as_ref()
                .and_then(|old| str_field(old, "action"))
                .map(str::to_owned),
            action_since: old.as_ref().and_then(|old| number(old, "actionSince")),
        }
    }

    /// Whether writing `kept` and `activity` would repeat what the file holds, moments after it was written.
    fn repeats(&self, kept: &Kept, activity: &Activity<'_>, now: u64) -> bool {
        self.same_state
            && !self.bg
            && activity.bg.is_empty()
            && now.saturating_sub(self.at) < REWRITE_MS
            && activity.tool == self.tool.as_deref()
            && kept.goal == self.goal
            && kept.action == self.action
            && kept.action_since == self.action_since
    }
}

/// The goal and call to write: a new one, none, or the old one when `keeps` (a busy or waiting state).
fn kept_activity(activity: &Activity<'_>, keeps: bool, prior: &Prior) -> Kept {
    Kept {
        goal: match activity.goal {
            None => prior.goal.clone().filter(|_| keeps),
            Some(Goal::Set(set)) => Some(set.clone()),
            Some(Goal::Clear) => None,
        },
        action: match activity.action {
            None => prior.action.clone().filter(|_| keeps),
            Some(Call::Set { label, .. }) => Some(label.clone()),
            Some(Call::Clear) => None,
        },
        action_since: match activity.action {
            None => prior
                .action_since
                .filter(|_| keeps && prior.action.is_some()),
            Some(Call::Set { since, .. }) => Some(*since),
            Some(Call::Clear) => None,
        },
    }
}

/// Records the goal and call of `kept`, each only when it is not empty.
fn insert_kept(record: &mut Map<String, Value>, kept: Kept) {
    if let Some(goal) = kept.goal.filter(|goal| !goal.is_empty()) {
        record.insert("goal".into(), goal.into());
    }

    if let Some(action) = kept.action.filter(|action| !action.is_empty()) {
        record.insert("action".into(), action.into());

        if let Some(since) = kept.action_since {
            record.insert("actionSince".into(), since.into());
        }
    }
}

/// Record `state` for `ws` unless it is the same state, with the same goal and call, written moments ago.
pub(crate) fn record_state(
    meta: &Path,
    ws: &str,
    state: State,
    now: u64,
    activity: &Activity<'_>,
) -> std::io::Result<()> {
    let Activity {
        bg,
        end_reason,
        tool,
        ..
    } = *activity;
    let file = agent_file(meta, ws);
    let prior = Prior::read(&file, state);
    let keeps = matches!(state, State::Busy | State::Waiting);
    let kept = kept_activity(activity, keeps, &prior);

    if prior.repeats(&kept, activity, now) {
        return Ok(());
    }

    if let Some(dir) = file.parent() {
        plain_dir(dir)?;
    }

    let mut record = Map::new();

    record.insert("state".into(), state.as_str().into());
    record.insert("at".into(), now.into());
    record.insert("since".into(), prior.since.unwrap_or(now).into());

    if let Some(tool) = tool {
        record.insert("tool".into(), tool.into());
    }

    insert_kept(&mut record, kept);

    if !bg.is_empty() {
        record.insert("bg".into(), bg.iter().copied().collect());
    }

    if let Some(reason) = end_reason {
        record.insert("reason".into(), reason.into());
    }

    write_atomic(&file, Value::Object(record).to_string().as_bytes()).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case("SessionStart", json!({"source": "startup"}), None, Some(State::Empty))]
    #[case("SessionStart", json!({"source": "resume"}), None, Some(State::Idle))]
    #[case("SessionStart", json!({"source": "compact"}), Some(State::Busy), Some(State::Idle))]
    #[case("PreToolUse", json!({}), Some(State::Waiting), None)]
    #[case("PreToolUse", json!({}), Some(State::Idle), Some(State::Busy))]
    #[case("PostToolUse", json!({}), Some(State::Waiting), Some(State::Busy))]
    #[case("PostToolUseFailure", json!({}), None, Some(State::Busy))]
    #[case("Notification", json!({"notification_type": "permission_prompt"}), Some(State::Busy), Some(State::Waiting))]
    #[case("Notification", json!({"notification_type": "permission_prompt"}), Some(State::Empty), None)]
    #[case("Notification", json!({"notification_type": "idle_prompt"}), Some(State::Busy), None)]
    #[case("StopFailure", json!({"error": "authentication_failed"}), Some(State::Busy), Some(State::Login))]
    #[case("StopFailure", json!({"error": "rate_limit"}), Some(State::Busy), None)]
    #[case("Notification", json!({"notification_type": "auth_success"}), Some(State::Login), Some(State::Idle))]
    #[case("Notification", json!({"notification_type": "auth_success"}), Some(State::Busy), None)]
    #[case("Notification", json!({"message": "Claude is waiting for your input"}), Some(State::Done), None)]
    #[case("Notification", json!({"message": "WAITING FOR YOUR INPUT."}), Some(State::Done), None)]
    #[case("Notification", json!({"message": "needs a decision"}), Some(State::Done), Some(State::Waiting))]
    #[case("PermissionRequest", json!({}), None, Some(State::Waiting))]
    #[case("Interrupt", json!({}), Some(State::Waiting), Some(State::Idle))]
    #[case("Interrupt", json!({"agent_id": "a1"}), Some(State::Waiting), None)]
    #[case("Interrupt", json!({}), Some(State::Busy), None)]
    #[case("PostToolUseFailure", json!({"tool_name": "AskUserQuestion", "is_interrupt": true}), None, Some(State::Idle))]
    #[case("PostToolUseFailure", json!({"tool_name": "Bash", "is_interrupt": true}), None, Some(State::Busy))]
    #[case("Stop", json!({}), None, Some(State::Done))]
    fn next(
        #[case] event: &str,
        #[case] input: Value,
        #[case] current: Option<State>,
        #[case] want: Option<State>,
    ) {
        assert_eq!(next_state(event, &input, current), want);
    }

    #[rstest]
    #[case(json!({"tool_name": "Bash"}), Some("Bash"))]
    #[case(json!({"message": "Claude needs your permission to use Edit."}), Some("Edit"))]
    #[case(json!({"tool_name": "bad name!", "message": "needs permission to use Write"}), Some("Write"))]
    #[case(json!({"message": "hello"}), None)]
    fn waiting(#[case] input: Value, #[case] want: Option<&str>) {
        assert_eq!(waiting_tool(&input).as_deref(), want);
    }

    fn written(meta: &Path, now: u64, action: Option<&Call>) -> String {
        record_state(
            meta,
            "w",
            State::Busy,
            now,
            &Activity {
                action,
                ..Activity::default()
            },
        )
        .unwrap();
        fs::read_to_string(agent_file(meta, "w")).unwrap()
    }

    #[test]
    fn an_unchanged_state_is_not_rewritten_within_two_seconds() {
        let dir = tempfile::tempdir().unwrap();
        let first = written(dir.path(), 10_000, None);

        assert_eq!(first, r#"{"state":"busy","at":10000,"since":10000}"#);
        assert_eq!(
            written(dir.path(), 11_999, None),
            first,
            "inside the window"
        );
        assert_eq!(
            written(dir.path(), 12_000, None),
            r#"{"state":"busy","at":12000,"since":10000}"#,
            "the window is over; since is kept"
        );
    }

    #[test]
    fn a_call_restarts_the_call_timer_and_a_finished_call_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let read = |since| Call::Set {
            label: "Read".to_owned(),
            since,
        };

        assert_eq!(
            written(dir.path(), 5_000, Some(&read(5_000))),
            r#"{"state":"busy","at":5000,"since":5000,"action":"Read","actionSince":5000}"#
        );
        assert_eq!(
            written(dir.path(), 5_100, Some(&read(5_100))),
            r#"{"state":"busy","at":5100,"since":5000,"action":"Read","actionSince":5100}"#
        );
        assert_eq!(
            written(dir.path(), 5_200, Some(&Call::Clear)),
            r#"{"state":"busy","at":5200,"since":5000}"#
        );
    }

    #[test]
    fn a_stale_busy_state_reads_as_none_unless_a_subagent_runs() {
        let dir = tempfile::tempdir().unwrap();

        written(dir.path(), 1_000, None);
        assert_eq!(
            read_state(dir.path(), "w", 1_000 + 600_000),
            Some(State::Busy)
        );
        assert_eq!(read_state(dir.path(), "w", 1_000 + 600_001), None);
    }
}
