//! The events a call earns: one record per access that would prompt or block. Targets only; no arguments, no prompt text.

use serde_json::{Map, Value, json};

use crate::access::{Ctx, accesses};
use crate::config::SandboxSection;
use crate::judge::{Verdict, judge};

/// Who made the call and when.
#[derive(Debug, Clone, Copy)]
pub struct Call<'a> {
    pub ctx: Ctx<'a>,
    /// The agent that made the call: `claude`.
    pub agent: &'a str,
    /// Epoch milliseconds.
    pub now: u64,
}

fn put(record: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    if let Some(text) = value.filter(|text| !text.is_empty()) {
        record.insert(key.to_owned(), json!(text));
    }
}

/// The event records for the hook payload `input`, in the order of the accesses. Allowed accesses are kept only with `log-allowed`.
#[must_use]
pub fn events(cfg: &SandboxSection, call: &Call<'_>, input: &Value) -> Vec<Value> {
    let str_of = |key: &str| input.get(key).and_then(Value::as_str);
    let tool = str_of("tool_name").unwrap_or("?");
    let sub = str_of("agent_id")
        .filter(|id| !id.is_empty())
        .and_then(|_| str_of("agent_type"));

    accesses(input, &call.ctx)
        .into_iter()
        .filter_map(|access| {
            let judged = judge(cfg, &access, &call.ctx)?;

            if judged.verdict == Verdict::Allow && !cfg.log_allowed {
                return None;
            }

            let mut record = Map::new();

            record.insert("kind".to_owned(), json!("sandbox"));
            record.insert("at".to_owned(), json!(call.now));
            record.insert("mode".to_owned(), json!("observe"));
            record.insert("ws".to_owned(), json!(call.ctx.ws));
            record.insert("agent".to_owned(), json!(call.agent));
            put(&mut record, "sub", sub);
            put(&mut record, "session", str_of("session_id"));
            record.insert("tool".to_owned(), json!(tool));
            record.insert("class".to_owned(), json!(access.kind.name()));
            record.insert("target".to_owned(), json!(access.target));
            put(&mut record, "program", access.program.as_deref());
            record.insert("verdict".to_owned(), json!(judged.verdict.name()));
            record.insert("rule".to_owned(), json!(judged.rule));
            record.insert("reason".to_owned(), json!(judged.reason));

            Some(Value::Object(record))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::config::Mode;

    fn cfg(log_allowed: bool) -> SandboxSection {
        SandboxSection {
            mode: Mode::Observe,
            log_allowed,
            ..SandboxSection::default()
        }
    }

    const CALL: Call<'static> = Call {
        ctx: Ctx {
            root: "/w",
            ws: "ws1",
            home: "/home/u",
        },
        agent: "claude",
        now: 7,
    };

    #[test]
    fn a_would_prompt_event_keeps_the_target_and_never_the_command() {
        let input = json!({
            "tool_name": "Bash", "session_id": "s1",
            "tool_input": { "command": "curl -H 'Authorization: Bearer hunter2' https://example.com/x" }
        });
        let got = events(&cfg(false), &CALL, &input);

        assert_eq!(
            got,
            vec![
                json!({"kind":"sandbox","at":7,"mode":"observe","ws":"ws1","agent":"claude","session":"s1","tool":"Bash","class":"exec","target":"curl","program":"curl","verdict":"would-prompt","rule":"exec","reason":"a program outside overbridge and the allow-exec list"}),
                json!({"kind":"sandbox","at":7,"mode":"observe","ws":"ws1","agent":"claude","session":"s1","tool":"Bash","class":"net","target":"example.com","program":"curl","verdict":"would-prompt","rule":"net","reason":"network access outside overbridge"}),
            ]
        );
        assert!(
            !got.iter()
                .any(|event| event.to_string().contains("hunter2"))
        );
    }

    #[test]
    fn allowed_accesses_are_kept_only_on_request() {
        let input = json!({ "tool_name": "Bash", "tool_input": { "command": "git status" } });

        assert_eq!(events(&cfg(false), &CALL, &input).len(), 0);
        assert_eq!(events(&cfg(true), &CALL, &input).len(), 1);
    }
}
