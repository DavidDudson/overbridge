//! `ob-hook guard [--record]`: the `PreToolUse` guard in one process.
//!
//! Decides the call ([`ob_guard::decide`]), keeps the denial the Stats tab counts, records the call
//! as `run` does for `PreToolUse` (with `--record`), and answers: exit 2 and the reason on stderr
//! to block, a JSON object on stdout for advice or for the orchestrator's safe removal.

use std::path::Path;
use std::sync::LazyLock;

use ob_guard::Verdict;
use ob_guard::config::{self, LonePoll};
use ob_guard::decide::decide;
use ob_guard::scope::Vars;
use ob_proto::hook;
use ob_shellview::js::{self, group, re, replace_with};
use regress::Regex;
use serde_json::{Map, Value, json};

use crate::classify::bash_class;
use crate::env::{Env, Nudge};
use crate::history::{append_trim, store_file};
use crate::lone_poll::{self, Sent};
use crate::lsp_refuse::refusal;
use crate::lsp_rules::Tuning;
use crate::providers::PROVIDERS;
use crate::run::{Ports, drop_refused, run};
use crate::timing::{self, Timer};
use crate::util::str_field;

/// A history file is cut to its newest half past this size (the same cap `run` uses).
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// The longest reason a denial keeps, in UTF-16 code units.
const MAX_REASON_UTF16_UNITS: usize = 160;

/// What the process does: the exit code and what it prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub code: u8,
    pub stdout: Option<String>,
    pub stderr: Option<String>,
}

static EXACT: LazyLock<Regex> = LazyLock::new(|| re(r"(run exactly: )`[^`]*`", "g"));
static PATH: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?<![\w<>])(?:~|\.{1,2})?/[\w.@~+-][^\s'"`),;:]*"#, "g"));
static HASH: LazyLock<Regex> = LazyLock::new(|| re(r"\b[0-9a-f]{7,40}\b", "g"));
static NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"\b\d+\b", "g"));

/// Collapses paths, hashes and numbers, so one rule with different arguments is one case.
fn normalize_reason(text: &str) -> String {
    let cleaned = text
        .strip_prefix("overbridge guard:")
        .map_or(text, |rest| rest.trim_start_matches(js::is_ws));
    let cleaned = replace_with(&EXACT, cleaned, true, |found| {
        format!(
            "{}`<command>`",
            group(found, cleaned, 1).unwrap_or_default()
        )
    });
    let cleaned = replace_with(&PATH, &cleaned, true, |_| "<path>".to_owned());
    let cleaned = replace_with(&HASH, &cleaned, true, |_| "<hash>".to_owned());
    let cleaned = replace_with(&NUMBER, &cleaned, true, |_| "<n>".to_owned());
    let cleaned = js::words(&cleaned).collect::<Vec<_>>().join(" ");

    js::utf16_prefix(&cleaned, MAX_REASON_UTF16_UNITS)
}

/// `guard:<first six words of the reason>`.
fn rule_id(reason: &str) -> String {
    let lower = reason.to_lowercase();
    let first: Vec<&str> = lower
        .split(|ch: char| !ch.is_ascii_lowercase() && !ch.is_ascii_digit())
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

/// The record for a call blocked with `reason`; only the command's class is kept.
fn guard_denial(input: &Value, reason: &str, at: u64) -> Value {
    let tool = str_field(input, "tool_name")
        .filter(|tool| !tool.is_empty())
        .unwrap_or("?");
    let reason = normalize_reason(ob_guard::recorded(reason));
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

/// Block with `message`: exit 2 and stderr.
fn blocked(message: &str) -> Outcome {
    Outcome {
        code: 2,
        stdout: None,
        stderr: Some(message.to_owned()),
    }
}

/// The answer when the guard times out: a read-only call goes ahead with a note, anything else is blocked.
#[must_use]
pub fn timed_out(tool: Option<&str>) -> Outcome {
    const READ_ONLY: [&str; 7] = [
        "Read",
        "Glob",
        "Grep",
        "WebFetch",
        "WebSearch",
        "TodoWrite",
        "Poll",
    ];
    let note = "overbridge guard: timed out before it could check this call";

    match tool {
        Some(tool) if READ_ONLY.contains(&tool) => Outcome {
            code: 0,
            stdout: Some(json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "additionalContext": format!("{note}. It ran unchecked because {tool} only reads.") } }).to_string()),
            stderr: None,
        },
        _ => blocked(&format!("{note}. The call is blocked to be safe. Retry the call.")),
    }
}

/// `None` when the payload is not a JSON object.
fn payload(raw: &str) -> Option<Value> {
    serde_json::from_str::<Value>(raw)
        .ok()
        .filter(Value::is_object)
}

/// What one guard run is asked: the payload from stdin, and `--record`.
#[derive(Debug, Clone, Copy)]
pub struct Call<'a> {
    pub raw: &'a str,
    pub record: bool,
}

/// Refuses a first whole read of a long Rust or TypeScript file, at refuse-once and only if nothing else blocked.
fn lsp_refusal(
    env: &Env,
    value: &Value,
    undecided: bool,
    ws: Option<&str>,
    now: u64,
) -> Option<String> {
    if !undecided || !env.lsp_nudge || env.is_off(Nudge::LspRefuse) {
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

/// Denials are kept for the Stats tab; an agent outside any workspace has no history.
fn record_denial(timer: &mut Timer, at: (&Path, &str), value: &Value, reason: &str, now: u64) {
    let (meta, ws) = at;

    if ws.is_empty() {
        return;
    }
    timer.run("denial", || {
        drop(append_trim(
            &store_file(meta, "history", ws),
            &guard_denial(value, reason, now),
            MAX_FILE_BYTES,
        ));
    });
}

/// `guard.lone-poll` on a `Poll` the other rules let through: the reason to refuse it. At `record`
/// it only counts what `refuse` would do. Fails open: an unreadable config or transcript refuses nothing.
fn lone_poll_refusal(env: &Env, value: &Value, at: (&Path, &str), now: u64) -> Option<String> {
    if str_field(value, "tool_name") != Some("Poll") {
        return None;
    }

    let mode = config::load(&env.root.join("config.yml"), PROVIDERS)
        .ok()?
        .lone_poll;
    let (meta, ws) = at;
    let would = match (mode, lone_poll::sent(value)) {
        (LonePoll::Off, _) | (_, Sent::Paired) | (LonePoll::Refuse, Sent::Unknown) => return None,
        (LonePoll::Refuse, Sent::Lone) => return Some(lone_poll::REASON.to_owned()),
        (LonePoll::Record, Sent::Lone) => "would refuse a lone Poll",
        (LonePoll::Record, Sent::Unknown) => "could not tell how a Poll was sent",
    };

    if !ws.is_empty() {
        let mut record = guard_denial(value, would, now);

        if let Some(fields) = record.as_object_mut() {
            fields.insert("source".into(), "would-deny".into());
        }

        drop(append_trim(
            &store_file(meta, "history", ws),
            &record,
            MAX_FILE_BYTES,
        ));
    }

    None
}

/// A refusal blocks; otherwise the permission prompt, the safe removal or the advice.
fn verdict_outcome(
    refused: Option<&String>,
    ask: Option<String>,
    allow_rm: Option<&String>,
    context: Option<String>,
) -> Outcome {
    let printed = |stdout| Outcome {
        code: 0,
        stdout,
        stderr: None,
    };

    match (refused, ask, allow_rm) {
        (Some(reason), ..) => blocked(&format!("overbridge guard: {reason}")),
        (None, Some(reason), _) => printed(Some(ob_guard::capacity::ask_output(
            &reason,
            context.as_deref(),
        ))),
        (None, None, Some(rm)) => printed(Some(ob_guard::rm_allow::allow_output(
            rm,
            context.as_deref(),
        ))),
        (None, None, None) => printed(context.map(|added| {
            json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "additionalContext": added } })
                .to_string()
        })),
    }
}

/// `raw` is the payload from stdin; `record` is `--record`.
pub fn execute(
    env: &Env,
    call: &Call<'_>,
    vars: &dyn Vars,
    ports: &Ports<'_>,
    timer: &mut Timer,
) -> Outcome {
    let Call { raw, record } = *call;
    let Some(mut value) = payload(raw) else {
        return blocked(
            "overbridge guard: internal error, the payload is not a JSON object. Blocking to be safe",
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
            "overbridge guard: internal error, the payload is not a hook input. Blocking to be safe",
        );
    };
    let now = (ports.now)();
    let decision = timer.run("rules", || decide(&input, vars, now, PROVIDERS));
    let ws = decision.ws.clone().or_else(|| env.ws().map(str::to_owned));
    let meta = env.meta();
    let (blocked_by, advice) = match &decision.verdict {
        Verdict::Block(reason) => (Some(reason.clone()), None),
        Verdict::Advice(advice) => (None, Some(advice.clone())),
        Verdict::Allow | Verdict::Deferred(_) => (None, None),
    };
    let reason = blocked_by.or_else(|| {
        let at = (meta.as_path(), ws.as_deref().unwrap_or_default());

        timer.run("lone-poll", || lone_poll_refusal(env, &value, at, now))
    });

    if let (Some(reason), Some(ws)) = (&reason, ws.as_deref()) {
        record_denial(timer, (&meta, ws), &value, reason, now);
    }

    if record {
        // the guard writes the call's one timing record itself
        let quiet = Env {
            timing: false,
            ..env.clone()
        };

        if let Some(object) = value.as_object_mut() {
            object.insert("hook_event_name".into(), "PreToolUse".into());
        }

        drop(run(&quiet, &value, ports, timer));
    }

    let context = advice.map(|advice| format!("overbridge guard: {advice}"));
    // only the orchestrator skips the prompt for a safe removal
    let allow_rm = decision.allow_rm.as_ref();
    let refusal = lsp_refusal(env, &value, reason.is_none(), ws.as_deref(), now);

    if let (Some(text), Some(ws)) = (&refusal, ws.as_deref()) {
        record_denial(timer, (&meta, ws), &value, text, now);
    }

    let refused = refusal.as_ref().or(reason.as_ref());
    let ask = refused.is_none().then(|| {
        timer.run("capacity", || {
            ob_guard::capacity::ask(
                &input,
                &env.root,
                ws.as_deref(),
                now,
                PROVIDERS.vocabulary(),
            )
        })
    });
    let outcome = verdict_outcome(refused, ask.flatten(), allow_rm, context);

    if record && outcome.code != 0 {
        drop_refused(env, &value, now);
    }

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
    #[case::a_block_wins(Some("no"), Some("full"), 2, None)]
    #[case::the_prompt_wins_over_a_safe_removal(
        None,
        Some("full"),
        0,
        Some("\"permissionDecision\":\"ask\"")
    )]
    #[case::a_safe_removal(None, None, 0, Some("\"permissionDecision\":\"allow\""))]
    fn a_block_beats_the_prompt_and_the_prompt_beats_an_allow(
        #[case] refused: Option<&str>,
        #[case] ask: Option<&str>,
        #[case] code: u8,
        #[case] printed: Option<&str>,
    ) {
        let refused = refused.map(str::to_owned);
        let rm = "ws".to_owned();
        let got = verdict_outcome(refused.as_ref(), ask.map(str::to_owned), Some(&rm), None);

        assert_eq!(got.code, code);
        assert_eq!(
            got.stdout
                .zip(printed)
                .is_some_and(|(out, part)| out.contains(part)),
            printed.is_some()
        );
    }

    #[rstest]
    #[case("overbridge guard: nope", "nope")]
    #[case(
        "cat /w/ws1/a.ts is outside workspace ws1. Only /w/ws1 is accessible",
        "cat <path> is outside workspace ws1. Only <path> is accessible"
    )]
    #[case(
        "run exactly: `overbridge check app -- ls`",
        "run exactly: `<command>`"
    )]
    #[case("commit abc1234def and 12 files", "commit <hash> and <n> files")]
    #[case("a   b\n c", "a b c")]
    #[case("overbridge guard:\n\t  nope \u{a0}", "nope")]
    #[case("said overbridge guard: nope", "said overbridge guard: nope")]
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
        assert_eq!(timed_out(Some("Read")).code, 0);
        assert_eq!(timed_out(Some("Bash")).code, 2);
        assert_eq!(timed_out(None).code, 2);
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "the reader holds whole numbers as exact floats"
    )]
    fn a_blocked_call_is_read_back() {
        let input =
            json!({"tool_name": "Bash", "tool_input": {"command": "git push --force origin x"}});
        let line = guard_denial(&input, "overbridge guard: use --force-with-lease", 5).to_string();
        let Ok(ob_history::record::Record::Denial(row)) = serde_json::from_str(&line) else {
            panic!("not read as a denial record");
        };

        assert_eq!(row.at, 5.0);
        assert_eq!(
            [&row.source, &row.tool, &row.rule, &row.reason],
            [
                "guard",
                "Bash",
                "guard:use-force-with-lease",
                "use --force-with-lease"
            ]
        );
        assert_eq!(row.cls.as_deref(), Some("git"));
    }
}
