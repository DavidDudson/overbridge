use super::{AGENT_KINDS, Block, block, default_agent_gate, default_check_wake, unwrap_or};
use crate::js::{Obj, def, js_keys, put, to_js_string};
use crate::problems::Problems;
use serde_json::{Value, json};

const AGENT_GATE_KEYS: &[&str] = &["max-running", "max-cpu-percent", "wait-seconds"];

const CHECK_WAKE_KEYS: &[&str] = &["agent-wait-seconds", "pause-after-minutes"];

/// The key `pause-after-minutes` replaces; the next major refuses it.
const OLD_PAUSE_AFTER: &str = "icebox-after-minutes";

const NATIVE_TOOLS_KEYS: &[&str] = &["mode", "allow"];

const NATIVE_MODES: &[&str] = &["off", "nudge", "ban"];

pub(crate) const ROLES: &[&str] = &[
    "orchestrator",
    "implementer",
    "reviewer",
    "check-wake",
    "planning",
];

/// The effort levels Claude Code takes.
pub const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

const RULE_CRITERIA: &[&str] = &["priority", "labels", "parent"];

/// A bare issue number in a rule's `parent` names no repo, and the rules apply to every repo.
pub(super) fn check_parents(pred: &mut Problems, parent: &[String], at: &str) {
    for (jdx, id) in parent.iter().enumerate() {
        let ticket = id.trim();
        let digits = ticket.strip_prefix('#').unwrap_or(ticket);

        if !digits.is_empty() && digits.bytes().all(|second| second.is_ascii_digit()) {
            pred.add(&format!("{at}.parent[{jdx}]"), &format!("\"{id}\" names no repo. The rules apply to every repo, so write a GitHub issue as owner/repo#{digits}"));
        }
    }
}

pub(super) fn parse_agent_rules(pred: &mut Problems, raw: Option<&Value>) -> Vec<Value> {
    let Some(raw) = raw.filter(|result| !result.is_null()) else {
        return Vec::new();
    };
    let Value::Array(raw) = raw else {
        pred.add(
            "agent-rules",
            "expected a list of { agent, priority, labels, parent }",
        );

        return Vec::new();
    };
    let mut out = Vec::new();

    for (idx, entry) in raw.iter().enumerate() {
        let at = format!("agent-rules[{idx}]");
        let Value::Object(entry) = entry else {
            pred.add(
                &at,
                "expected a mapping with agent and at least one of priority, labels, parent",
            );

            continue;
        };
        let mut allowed = vec!["agent"];
        allowed.extend(RULE_CRITERIA);
        pred.unknown_keys(entry, &allowed, &at);
        let agent_text = pred.string(entry, "agent", &at, true);
        let agent = pred.one_of(agent_text.as_deref(), AGENT_KINDS, &format!("{at}.agent"));
        let priority = pred.string_list(entry, "priority", &at).unwrap_or_default();
        let labels = pred.string_list(entry, "labels", &at).unwrap_or_default();
        let parent = pred.string_list(entry, "parent", &at).unwrap_or_default();

        check_parents(pred, &parent, &at);

        if priority.is_empty() && labels.is_empty() && parent.is_empty() {
            pred.add(
                &at,
                &format!(
                    "set at least one of {}. The top-level agent is the default for every item",
                    RULE_CRITERIA.join(", ")
                ),
            );

            continue;
        }

        if let Some(agent) = agent {
            out.push(
                json!({ "agent": agent, "priority": priority, "labels": labels, "parent": parent }),
            );
        }
    }

    out
}

pub(super) fn parse_agent_gate(pred: &mut Problems, raw: Option<&Value>) -> Value {
    match block(
        pred,
        raw,
        "agent-gate",
        &format!(
            "expected false or a mapping with {}",
            AGENT_GATE_KEYS.join(", ")
        ),
    ) {
        Block::Off => {
            let mut data = default_agent_gate();
            put(&mut data, "enabled", false.into());

            data
        }
        Block::Default => default_agent_gate(),
        Block::Map(raw) => {
            pred.unknown_keys(raw, AGENT_GATE_KEYS, "agent-gate");
            let max_running = pred.positive_int(raw, "max-running", "agent-gate", None);
            let cpu = pred.positive_int(raw, "max-cpu-percent", "agent-gate", None);
            let wait = pred.positive_int(raw, "wait-seconds", "agent-gate", None);

            json!({ "enabled": true, "maxRunning": unwrap_or(max_running, 6), "maxCpuPercent": unwrap_or(cpu, 85), "waitSeconds": unwrap_or(wait, 600) })
        }
    }
}

pub(super) fn parse_check_wake(pred: &mut Problems, raw: Option<&Value>) -> Value {
    match block(
        pred,
        raw,
        "check-wake",
        &format!(
            "expected false or a mapping with {}",
            CHECK_WAKE_KEYS.join(", ")
        ),
    ) {
        Block::Off => {
            let mut data = default_check_wake();
            put(&mut data, "enabled", false.into());

            data
        }
        Block::Default => default_check_wake(),
        Block::Map(raw) => {
            let old = (!pred.next_major).then_some(OLD_PAUSE_AFTER);
            let keys: Vec<&str> = CHECK_WAKE_KEYS.iter().copied().chain(old).collect();
            pred.unknown_keys(raw, &keys, "check-wake");
            let wait = pred.positive_int(raw, "agent-wait-seconds", "check-wake", None);
            let key = old
                .filter(|_| !raw.contains_key("pause-after-minutes"))
                .filter(|old| raw.contains_key(*old))
                .unwrap_or("pause-after-minutes");
            let pause = if raw.get(key) == Some(&Value::Bool(false)) {
                0
            } else {
                unwrap_or(pred.positive_int(raw, key, "check-wake", None), 10)
            };

            json!({ "enabled": true, "agentWaitSeconds": unwrap_or(wait, 30), "iceboxAfterMinutes": pause })
        }
    }
}

pub(super) fn parse_native_tools(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let default = json!({ "mode": "ban", "allow": [] });

    match block(
        pred,
        raw,
        "native-tools",
        &format!(
            "expected false or a mapping with {}",
            NATIVE_TOOLS_KEYS.join(", ")
        ),
    ) {
        Block::Off => json!({ "mode": "off", "allow": [] }),
        Block::Default => default,
        Block::Map(raw) => {
            pred.unknown_keys(raw, NATIVE_TOOLS_KEYS, "native-tools");
            let text = pred.string(raw, "mode", "native-tools", false);
            let mode = pred
                .one_of(text.as_deref(), NATIVE_MODES, "native-tools.mode")
                .unwrap_or("ban");
            let allow = pred
                .string_list(raw, "allow", "native-tools")
                .unwrap_or_default();

            json!({ "mode": mode, "allow": allow })
        }
    }
}

fn env_name_fault(name: &str) -> Option<String> {
    let mut chars = name.chars();
    let valid = chars
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_');

    if !valid {
        return Some(
            "expected a name made of letters, digits and _, not starting with a digit".into(),
        );
    }

    name.starts_with("OVERBRIDGE_")
        .then(|| "OVERBRIDGE_* variables are set by overbridge".into())
}

pub(super) fn parse_agent_launch(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let Some(raw) = raw.filter(|result| !result.is_null()) else {
        return json!({});
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "agent-launch",
            &format!(
                "expected a mapping of agent ({}) to env and args",
                AGENT_KINDS.join(", ")
            ),
        );

        return json!({});
    };

    pred.unknown_keys(raw, AGENT_KINDS, "agent-launch");
    let mut out = Obj::new();

    for kind in AGENT_KINDS {
        let Some(layer) = def(raw, kind) else {
            continue;
        };
        let at = format!("agent-launch.{kind}");
        let Value::Object(layer) = layer else {
            pred.add(&at, "expected a mapping with env and args");

            continue;
        };

        pred.unknown_keys(layer, &["env", "args"], &at);
        let env = def(layer, "env");

        if let Some(env) = env
            && !env.is_object()
        {
            pred.add(
                &format!("{at}.env"),
                "expected a mapping of variable name to value",
            );
        }

        let pairs = match env {
            Some(Value::Object(env)) => env_pairs(pred, env, &at),
            _ => Obj::new(),
        };

        let args = pred.string_list(layer, "args", &at).unwrap_or_default();
        out.insert((*kind).into(), json!({ "env": pairs, "args": args }));
    }

    Value::Object(out)
}

/// The same rule as `ob_ws::model_fault`.
fn model_name_fault(name: &str) -> Option<&'static str> {
    let mut chars = name.chars();
    let fits = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && chars.all(|found| {
            found.is_ascii_alphanumeric()
                || matches!(found, '.' | '_' | ':' | '/' | '[' | ']' | '-')
        });

    (!fits).then_some(
        "expected a model name or alias such as opus or claude-opus-5-6: letters, digits and . _ : / [ ] -, starting with a letter or digit",
    )
}

/// `agent-roles`: role name to `{ model, effort }`. Left out of the result when unset, so no role changes how an agent starts.
pub(super) fn parse_agent_roles(pred: &mut Problems, raw: Option<&Value>) -> Option<Value> {
    let raw = raw.filter(|result| !result.is_null())?;
    let Value::Object(raw) = raw else {
        pred.add(
            "agent-roles",
            &format!(
                "expected a mapping of role ({}) to model and effort",
                ROLES.join(", ")
            ),
        );

        return None;
    };

    pred.unknown_keys(raw, ROLES, "agent-roles");
    let mut out = Obj::new();

    for role in ROLES {
        let Some(layer) = def(raw, role) else {
            continue;
        };
        let at = format!("agent-roles.{role}");
        let Value::Object(layer) = layer else {
            pred.add(&at, "expected a mapping with model and effort");

            continue;
        };

        let keys: &[&str] = if *role == "planning" {
            &["model", "effort", "high-usage"]
        } else {
            &["model", "effort"]
        };
        pred.unknown_keys(layer, keys, &at);
        let mut entry = Obj::new();

        if let Some(model) = pred.string(layer, "model", &at, false) {
            match model_name_fault(&model) {
                Some(fault) => pred.add(&format!("{at}.model"), fault),
                None => drop(entry.insert("model".into(), model.into())),
            }
        }
        let effort = pred.string(layer, "effort", &at, false);

        if let Some(level) = pred.one_of(effort.as_deref(), EFFORTS, &format!("{at}.effort")) {
            entry.insert("effort".into(), level.into());
        }
        if *role == "planning"
            && let Some(high) = parse_high_usage(pred, layer, &at)
        {
            entry.insert("highUsage".into(), high);
        }
        out.insert((*role).into(), Value::Object(entry));
    }

    Some(Value::Object(out))
}

/// `repos.<name>.agent-roles`, as [`parse_agent_roles`] reads the global block.
pub(super) fn parse_repo_roles(pred: &mut Problems, raw: Option<&Value>) -> Option<Value> {
    if raw.and_then(|value| value.get("orchestrator")).is_some() {
        pred.add(
            "agent-roles.orchestrator",
            "the orchestrator serves every repo, so set it at the top level",
        );
    }
    let roles: Option<Value> = raw.cloned().map(|mut value| {
        if let Some(map) = value.as_object_mut() {
            map.shift_remove("orchestrator");
        }
        value
    });

    parse_agent_roles(pred, roles.as_ref())
}

/// `agent-roles.planning.high-usage`: the effort from `at` percent of either usage limit on. Both keys are needed.
fn parse_high_usage(pred: &mut Problems, layer: &Obj, at: &str) -> Option<Value> {
    let raw = def(layer, "high-usage")?;
    let at = format!("{at}.high-usage");
    let Value::Object(raw) = raw else {
        pred.add(&at, "expected a mapping with at and effort");

        return None;
    };
    pred.unknown_keys(raw, &["at", "effort"], &at);
    let percent = def(raw, "at")
        .and_then(Value::as_u64)
        .filter(|percent| (1..=100).contains(percent));

    if percent.is_none() {
        pred.add(
            &format!("{at}.at"),
            "expected a whole percent from 1 to 100",
        );
    }
    let effort = pred.string(raw, "effort", &at, true);
    let level = pred.one_of(effort.as_deref(), EFFORTS, &format!("{at}.effort"));

    Some(json!({ "at": percent?, "effort": level? }))
}

/// A bad name or value is reported at `at`.
fn env_pairs(pred: &mut Problems, env: &Obj, at: &str) -> Obj {
    let mut pairs = Obj::new();

    for name in js_keys(env) {
        if let Some(fault) = env_name_fault(name) {
            pred.add(&format!("{at}.env.{name}"), &fault);
            continue;
        }

        match &env[name.as_str()] {
            val @ (Value::String(_) | Value::Number(_) | Value::Bool(_)) => {
                pairs.insert(name.clone(), to_js_string(val).into());
            }
            Value::Null | Value::Array(_) | Value::Object(_) => pred.add(
                &format!("{at}.env.{name}"),
                "expected a string, number or boolean",
            ),
        }
    }
    pairs
}
