//! The records the agent hook writes for every Claude Code event.

use serde::{Deserialize, Serialize};

use crate::extra::Extra;

open_enum! {
    /// A Claude Code hook event that is recorded.
    ClaudeEvent {
        SessionStart => "SessionStart",
        UserPromptSubmit => "UserPromptSubmit",
        PreToolUse => "PreToolUse",
        PostToolUse => "PostToolUse",
        PostToolUseFailure => "PostToolUseFailure",
        Notification => "Notification",
        Stop => "Stop",
        SessionEnd => "SessionEnd",
        PreCompact => "PreCompact",
        PostCompact => "PostCompact",
        StopFailure => "StopFailure",
        SubagentStart => "SubagentStart",
        SubagentStop => "SubagentStop",
    }
}

open_enum! {
    /// A coarse class for a command, so history never keeps a Bash call's text.
    CommandClass {
        Test => "test",
        Lint => "lint",
        Build => "build",
        Typecheck => "typecheck",
        Format => "format",
        Git => "git",
        Budget => "budget",
        Deps => "deps",
        Visual => "visual",
        Docs => "docs",
        Codegen => "codegen",
        Other => "other",
    }
}

/// What an interpreter script does, never its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScriptProfile {
    pub interp: String,
    /// Script size in characters; 0 when it is a file the command only names.
    pub bytes: u64,
    pub imports: Vec<String>,
    pub reads: u64,
    pub writes: u64,
    /// Whether it reads or writes JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One recorded hook event of the Claude agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ClaudeRecord {
    /// Epoch ms.
    pub at: u64,
    pub event: ClaudeEvent,
    /// The tool, on `PreToolUse` and `PostToolUse`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// Pairs a `PreToolUse` with its `PostToolUse`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// What a Bash call is, never its text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cls: Option<CommandClass>,
    /// What the call ran: a program and at most a subcommand, or a Skill name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// A Bash call's normalised pattern.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    /// Commands a Bash call chains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segs: Option<u64>,
    /// How many of the joins are pipes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<ScriptProfile>,
    /// Characters of stdout (or all text) a call returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<u64>,
    /// Characters of stderr.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub err: Option<u64>,
    /// Lines of stdout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<u64>,
    /// Why a call failed, as a fixed class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail: Option<String>,
    /// Claude's session id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// A `Notification`'s type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ntype: Option<String>,
    /// A `SessionStart`'s source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// A compaction event's trigger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    /// A `UserPromptSubmit`'s length in characters, never its text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chars: Option<u64>,
    /// A prompt the watch sent: automation, not a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto: Option<bool>,
    /// A subagent's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The subagent's type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atype: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}
