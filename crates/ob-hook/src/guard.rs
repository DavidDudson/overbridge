//! `ob-hook guard [--record]`: the `PreToolUse` guard in one process, as `guardMain` in `src/guard.ts`.
//!
//! It decides the call ([`ob_guard::decide`]), keeps the denial
//! the Stats tab counts, records the call as `run` does for `PreToolUse` (with `--record`), and answers: exit 2 and the reason on stderr to block, a JSON object on
//! stdout for advice or for the orchestrator's safe removal.

use std::sync::LazyLock;

use ob_guard::decide::decide;
use ob_guard::scope::Vars;
use ob_guard::{Agent, Verdict};
use ob_proto::hook;
use ob_shellview::js::{self, group, re, replace_with};
use regress::Regex;
use serde_json::{Map, Value, json};

use crate::agy::{from_agy, tool_decision};
use crate::classify::bash_class;
use crate::env::{Env, Nudge};
use crate::history::{append_trim, store_file};
use crate::lsp_refuse::refusal;
use crate::lsp_rules::Tuning;
use crate::run::{Ports, run};
use crate::timing::{self, Timer};
use crate::util::str_field;

/// A history file is cut to its newest half past this size (the same cap `run` uses).
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// The longest reason a denial keeps, in UTF-16 code units (the TypeScript `slice` length).
const MAX_REASON_UTF16_UNITS: usize = 160;

/// What the process does: the exit code and what it prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub code: u8,
    pub stdout: Option<String>,
    pub stderr: Option<String>,
}

static LEAD: LazyLock<Regex> = LazyLock::new(|| re(r"^overbridge guard:\s*", ""));
static EXACT: LazyLock<Regex> = LazyLock::new(|| re(r"(run exactly: )`[^`]*`", "g"));
static PATH: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?<![\w<>])(?:~|\.{1,2})?/[\w.@~+-][^\s'"`),;:]*"#, "g"));
static HASH: LazyLock<Regex> = LazyLock::new(|| re(r"\b[0-9a-f]{7,40}\b", "g"));
static NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"\b\d+\b", "g"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"\s+", "g"));
static NON_WORD: LazyLock<Regex> = LazyLock::new(|| re(r"[^a-z0-9]+", "g"));

/// `normalizeReason`: paths, hashes and numbers collapse, so one rule with different arguments is one case.
fn normalize_reason(text: &str) -> String {
    let cleaned = replace_with(&LEAD, text, false, |_| String::new());
    let cleaned = replace_with(&EXACT, &cleaned, true, |found| {
        format!(
            "{}`<command>`",
            group(found, &cleaned, 1).unwrap_or_default()
        )
    });
    let cleaned = replace_with(&PATH, &cleaned, true, |_| "<path>".to_owned());
    let cleaned = replace_with(&HASH, &cleaned, true, |_| "<hash>".to_owned());
    let cleaned = replace_with(&NUMBER, &cleaned, true, |_| "<n>".to_owned());
    let cleaned = replace_with(&SPACES, &cleaned, true, |_| " ".to_owned());

    js::utf16_prefix(cleaned.trim(), MAX_REASON_UTF16_UNITS)
}

/// `ruleId("guard", …)`: `guard:<first six words of the reason>`.
fn rule_id(reason: &str) -> String {
    let lower = reason.to_lowercase();
    let words = replace_with(&NON_WORD, &lower, true, |_| " ".to_owned());
    let first: Vec<&str> = words
        .split(' ')
        .filter(|world| !world.is_empty())
        .take(6)
        .collect();

    format!(
        "guard:{}",
        if first.is_empty() {
            "unknown".to_owned()
        } else {
            first.join("-")
        }
    )
}

/// `guardDenial`: the record for a call the guard blocked with `reason`; nothing of the command is kept but its class.
fn guard_denial(input: &Value, reason: &str, at: u64) -> Value {
    let tool = str_field(input, "tool_name")
        .filter(|tool| !tool.is_empty())
        .unwrap_or("?");
    let reason = normalize_reason(reason);
    let mut record = Map::new();

    record.insert("kind".into(), "denial".into());
    record.insert("at".into(), at.into());
    record.insert("source".into(), "guard".into());
    record.insert("tool".into(), tool.into());
    record.insert("rule".into(), rule_id(&reason).into());
    record.insert("reason".into(), reason.into());

    if tool == "Bash"
        && let Some(command) = str_field(input.get("tool_input").unwrap_or(&Value::Null), "command")
    {
        record.insert("cls".into(), bash_class(command).into());
    }

    Value::Object(record)
}

/// Block with `message`: exit 2 and stderr for Claude; for agy, exit 0 with its JSON deny on stdout (agy reads nothing at all as allow).
fn blocked(agent: Agent, message: &str) -> Outcome {
    match agent {
        Agent::Claude => Outcome {
            code: 2,
            stdout: None,
            stderr: Some(message.to_owned()),
        },
        Agent::Agy => Outcome {
            code: 0,
            stdout: Some(tool_decision(Some(message))),
            stderr: None,
        },
    }
}

/// The answer when the guard ran out of time before deciding: a call that only reads goes ahead with a note, anything else is blocked.
#[must_use]
pub fn timed_out(tool: Option<&str>, agent: Agent) -> Outcome {
    const READ_ONLY: [&str; 6] = ["Read", "Glob", "Grep", "WebFetch", "WebSearch", "TodoWrite"];
    let note = "overbridge guard: timed out before it could check this call";

    match tool {
        Some(tool) if agent == Agent::Claude && READ_ONLY.contains(&tool) => Outcome {
            code: 0,
            stdout: Some(json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "additionalContext": format!("{note}; it ran unchecked because {tool} only reads.") } }).to_string()),
            stderr: None,
        },
        _ => blocked(agent, &format!("{note}; blocking to be safe. Retry the call.")),
    }
}

/// The payload as the guard reads it: Claude's as sent, agy's translated to Claude's shape. `None` when it is not JSON (an object, for Claude).
fn payload(raw: &str, agent: Agent) -> Option<Value> {
    let parsed = serde_json::from_str::<Value>(raw).ok()?;

    match agent {
        Agent::Claude => parsed.is_object().then_some(parsed),
        Agent::Agy => Some(from_agy(&parsed)),
    }
}

/// What one guard run is asked: the payload from stdin, and `--record`.
#[derive(Debug, Clone, Copy)]
pub struct Call<'a> {
    pub raw: &'a str,
    pub record: bool,
}

/// The refusal of a first whole read of a long Rust or TypeScript file, when the rule runs at refuse-once and nothing else blocked the call.
fn lsp_refusal(
    env: &Env,
    value: &Value,
    undecided: bool,
    ws: Option<&str>,
    now: u64,
) -> Option<String> {
    if !undecided || !env.lsp_nudge || env.is_off(Nudge::LspRefuse) || env.agent != Agent::Claude {
        return None;
    }

    refusal(
        &env.meta(),
        ws.filter(|name| !name.is_empty())?,
        value,
        now,
        Tuning::default(),
    )
}

/// Decide, record and answer one `PreToolUse` call. `raw` is the payload from stdin; `record` is `--record` (agy's guard always records: it takes one decision per hook entry).
pub fn execute(
    env: &Env,
    call: &Call<'_>,
    vars: &dyn Vars,
    ports: &Ports<'_>,
    timer: &mut Timer,
) -> Outcome {
    let Call { raw, record } = *call;
    let agent = env.agent;
    let Some(mut value) = payload(raw, agent) else {
        return blocked(
            agent,
            "overbridge guard: internal error, blocking to be safe: the payload is not a JSON object",
        );
    };

    timer.payload(
        str_field(&value, "hook_event_name"),
        str_field(&value, "tool_name"),
    );

    // an event name this build does not list must not make the guard fail
    let mut typed = value.clone();

    if let Some(object) = typed.as_object_mut() {
        object.remove("hook_event_name");
    }

    let Ok(input) = serde_json::from_value::<hook::Input>(typed) else {
        return blocked(
            agent,
            "overbridge guard: internal error, blocking to be safe: the payload is not a hook input",
        );
    };
    let now = (ports.now)();
    let decision = timer.run("rules", || decide(&input, vars, "", now, agent));
    let ws = decision.ws.clone().or_else(|| env.ws().map(str::to_owned));
    let meta = env.meta();
    let (reason, advice) = match &decision.verdict {
        Verdict::Block(reason) => (Some(reason.clone()), None),
        Verdict::Advice(advice) => (None, Some(advice.clone())),
        Verdict::Allow | Verdict::Deferred(_) => (None, None),
    };

    // history keeps each denial for the Stats tab; an agent outside any workspace has no history to write to
    if let (Some(reason), Some(ws)) = (&reason, ws.as_deref().filter(|world| !world.is_empty())) {
        timer.run("denial", || {
            drop(append_trim(
                &store_file(&meta, "history", ws),
                &guard_denial(&value, reason, now),
                MAX_FILE_BYTES,
            ));
        });
    }

    if record || agent == Agent::Agy {
        // the guard writes the call's one timing record itself
        let quiet = Env {
            timing: false,
            ..env.clone()
        };

        if let (Agent::Claude, Some(object)) = (agent, value.as_object_mut()) {
            object.insert("hook_event_name".into(), "PreToolUse".into());
        }

        drop(run(&quiet, &value, ports, timer));
    }

    let context = advice.map(|advice| format!("overbridge guard: {advice}"));
    // only Claude's orchestrator skips the prompt for a safe removal
    let allow_rm = decision
        .allow_rm
        .as_ref()
        .filter(|_| agent == Agent::Claude);
    let refusal = lsp_refusal(env, &value, reason.is_none(), ws.as_deref(), now);

    if let (Some(text), Some(ws)) = (&refusal, ws.as_deref()) {
        timer.run("denial", || {
            drop(append_trim(
                &store_file(&meta, "history", ws),
                &guard_denial(&value, text, now),
                MAX_FILE_BYTES,
            ));
        });
    }

    let outcome = match (refusal.as_ref().or(reason.as_ref()), allow_rm) {
        (Some(reason), _) => blocked(agent, &format!("overbridge guard: {reason}")),
        (None, Some(rm)) => Outcome { code: 0, stdout: Some(ob_guard::rm_allow::allow_output(rm, context.as_deref())), stderr: None },
        (None, None) => Outcome {
            code: 0,
            stdout: context.map(|ch| json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "additionalContext": ch } }).to_string()),
            stderr: None,
        },
    };

    if env.timing
        && let Some(ws) = ws.as_deref().filter(|world| !world.is_empty())
    {
        timing::append(
            &meta,
            ws,
            &timer.finish_as(
                (ports.now)(),
                "guard",
                if reason.is_some() || refusal.is_some() {
                    "block"
                } else {
                    "ok"
                },
            ),
        );
    }

    outcome
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("overbridge guard: nope", "nope")]
    #[case(
        "cat /w/ws1/a.ts is outside workspace ws1; only /w/ws1 is accessible",
        "cat <path> is outside workspace ws1; only <path> is accessible"
    )]
    #[case(
        "run exactly: `overbridge check app -- ls`",
        "run exactly: `<command>`"
    )]
    #[case("commit abc1234def and 12 files", "commit <hash> and <n> files")]
    #[case("a   b\n c", "a b c")]
    fn reasons_collapse_to_a_rule(#[case] text: &str, #[case] want: &str) {
        assert_eq!(normalize_reason(text), want);
    }

    #[test]
    fn the_rule_is_the_first_six_words() {
        assert_eq!(
            rule_id("the orchestrator only coordinates, so <path> is not allowed here"),
            "guard:the-orchestrator-only-coordinates-so-path"
        );
        assert_eq!(rule_id("!!!"), "guard:unknown");
    }

    #[test]
    fn a_bash_denial_keeps_the_class_and_never_the_command() {
        let input = json!({ "tool_name": "Bash", "tool_input": { "command": "git push --force origin x" } });
        let record = guard_denial(&input, "overbridge guard: use --force-with-lease", 5);

        assert_eq!(record["rule"], "guard:use-force-with-lease");
        assert_eq!(record["tool"], "Bash");
        assert!(record["cls"].is_string());
        assert!(!record.to_string().contains("origin"));
    }

    #[test]
    fn running_out_of_time_lets_a_read_through_and_blocks_the_rest() {
        assert_eq!(timed_out(Some("Read"), Agent::Claude).code, 0);
        assert_eq!(timed_out(Some("Bash"), Agent::Claude).code, 2);
        assert_eq!(timed_out(None, Agent::Claude).code, 2);
    }
}
