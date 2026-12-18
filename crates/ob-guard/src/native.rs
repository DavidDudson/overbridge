//! The guard's `native-tools` rule: an `overbridge` call in Bash that has a native tool is refused or advised.
//!
//! The verdict names the tool call that replaces it, from the table in `proto/native-tools.json` (edited by hand).

use std::sync::LazyLock;

use serde_json::{Map, Value};

use crate::tools::NativeMode;

const TABLE: &str = include_str!("../../../proto/native-tools.json");

/// Who may call a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Any,
    Workspace,
    Orchestrator,
}

/// Who is asking: a workspace's agent or the orchestrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Workspace,
    Orchestrator,
}

#[derive(Debug)]
struct Positional {
    name: String,
    required: bool,
    rest: bool,
    text: bool,
}

#[derive(Debug)]
struct Flag {
    name: String,
    boolean: bool,
}

#[derive(Debug)]
struct Spec {
    tool: String,
    cli: Vec<String>,
    positionals: Vec<Positional>,
    flags: Vec<Flag>,
    json: bool,
    scope: Scope,
}

#[derive(Debug, Default)]
struct Table {
    tools: Vec<Spec>,
    stays_shell: Vec<String>,
}

fn strings(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array).map_or_default(|arg| {
        arg.iter()
            .filter_map(|state| state.as_str().map(str::to_owned))
            .collect()
    })
}

fn flag_of(val: &Value, key: &str) -> bool {
    val.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn name_of(val: &Value) -> String {
    val.get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn spec_of(val: &Value) -> Option<Spec> {
    let scope = match val.get("scope")?.as_str()? {
        "any" => Scope::Any,
        "workspace" => Scope::Workspace,
        "orchestrator" => Scope::Orchestrator,
        _ => return None,
    };

    Some(Spec {
        tool: val.get("tool")?.as_str()?.to_owned(),
        cli: strings(val.get("cli")),
        positionals: val
            .get("positionals")?
            .as_array()?
            .iter()
            .map(|path| Positional {
                name: name_of(path),
                required: flag_of(path, "required"),
                rest: flag_of(path, "rest"),
                text: flag_of(path, "text"),
            })
            .collect(),
        flags: val
            .get("flags")?
            .as_array()?
            .iter()
            .map(|file| Flag {
                name: name_of(file),
                boolean: file.get("type").and_then(Value::as_str) == Some("boolean"),
            })
            .collect(),
        json: flag_of(val, "json"),
        scope,
    })
}

/// The table; empty when the embedded file does not parse (a test fails then, and no call is advised).
static NATIVE: LazyLock<Table> = LazyLock::new(|| {
    let Ok(val) = serde_json::from_str::<Value>(TABLE) else {
        return Table::default();
    };

    Table {
        tools: val
            .get("tools")
            .and_then(Value::as_array)
            .map_or_default(|arg| arg.iter().filter_map(spec_of).collect()),
        stays_shell: val
            .get("staysShell")
            .and_then(Value::as_array)
            .map_or_default(|arg| {
                arg.iter()
                    .filter_map(|state| state.get("cli").and_then(Value::as_str).map(str::to_owned))
                    .collect()
            }),
    }
});

/// The spec for the CLI words (after `overbridge`), the longest prefix first, the earlier row on a tie.
fn spec_for(words: &[String]) -> Option<&'static Spec> {
    let mut best: Option<&'static Spec> = None;

    for state in &NATIVE.tools {
        let hit = state
            .cli
            .iter()
            .enumerate()
            .all(|(idx, ws)| words.get(idx) == Some(ws));

        if hit && best.is_none_or(|second| state.cli.len() > second.cli.len()) {
            best = Some(state);
        }
    }

    best
}

/// The flag `name` names; `-a` is `--all`.
fn flag_named<'s>(state: &'s Spec, name: &str) -> Option<&'s Flag> {
    let find = |num: &str| state.flags.iter().find(|file| file.name == num);

    find(name).or_else(|| if name == "a" { find("all") } else { None })
}

/// Why a CLI call's words do not become tool arguments.
#[derive(Debug, thiserror::Error)]
enum ArgError {
    #[error("missing {0}")]
    Missing(String),
    #[error("extra words {0}")]
    Extra(String),
    #[error("the flag {0} has no tool argument")]
    UnknownFlag(String),
    #[error("{0} needs a value")]
    NeedsValue(String),
}

/// The positionals of `state` bound to `words`, or why they do not fit.
fn bind_positionals(state: &Spec, words: &[String]) -> Result<Map<String, Value>, ArgError> {
    let mut args = Map::new();
    let required = state
        .positionals
        .iter()
        .filter(|path| path.required)
        .count();
    let optional = state
        .positionals
        .len()
        .saturating_sub(required)
        .min(words.len().saturating_sub(required));
    let mut used = 0;
    let mut skip_optional = state
        .positionals
        .len()
        .saturating_sub(required)
        .saturating_sub(optional);

    for path in &state.positionals {
        if !path.required && skip_optional > 0 {
            skip_optional = skip_optional.saturating_sub(1);
            continue;
        }

        if path.rest {
            let tail = words
                .iter()
                .skip(used)
                .cloned()
                .map(Value::String)
                .collect();

            args.insert(path.name.clone(), Value::Array(tail));
            used = words.len();
        } else if path.text {
            let text = words
                .iter()
                .skip(used)
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");

            args.insert(path.name.clone(), Value::String(text));
            used = words.len();
        } else if let Some(ws) = words.get(used) {
            args.insert(path.name.clone(), Value::String(ws.clone()));
            used = used.saturating_add(1);
        } else if path.required {
            return Err(ArgError::Missing(path.name.clone()));
        }
    }

    if used < words.len() {
        return Err(ArgError::Extra(
            words
                .iter()
                .skip(used)
                .cloned()
                .collect::<Vec<_>>()
                .join(" "),
        ));
    }

    Ok(args)
}

/// Why `rest` could not become tool arguments, or the arguments, in the order `toArgs` builds them: positionals, then flags as typed.
fn to_args(state: &Spec, rest: &[String]) -> Result<Map<String, Value>, ArgError> {
    let mut flagged = Map::new();
    let mut words: Vec<String> = Vec::new();
    let mut idx = 0;

    while let Some(ws) = rest.get(idx) {
        if ws == "--" {
            words.extend(rest.iter().skip(idx.saturating_add(1)).cloned());
            break;
        }

        if !ws.starts_with('-') || ws == "-" {
            words.push(ws.clone());
            idx = idx.saturating_add(1);
            continue;
        }

        let (raw, inline) = match ws.split_once('=') {
            Some((raw, inline)) => (raw, Some(inline)),
            None => (ws.as_str(), None),
        };
        let name = raw
            .strip_prefix("--")
            .or_else(|| raw.strip_prefix('-'))
            .unwrap_or(raw);
        let found = flag_named(state, name);

        if name == "json" && state.json {
            idx = idx.saturating_add(1);
            continue;
        }

        let Some(file) = found else {
            return Err(ArgError::UnknownFlag(raw.to_owned()));
        };

        if file.boolean {
            flagged.insert(file.name.clone(), Value::Bool(true));
            idx = idx.saturating_add(1);
            continue;
        }

        let value = inline.or_else(|| {
            idx = idx.saturating_add(1);
            rest.get(idx).map(String::as_str)
        });

        let Some(value) = value else {
            return Err(ArgError::NeedsValue(raw.to_owned()));
        };

        flagged.insert(file.name.clone(), Value::String(value.to_owned()));
        idx = idx.saturating_add(1);
    }

    let mut args = bind_positionals(state, &words)?;

    for (kind, val) in flagged {
        args.insert(kind, val);
    }

    Ok(args)
}

/// A tool call as Claude shows it: `mcp__overbridge__status {"all":true}`.
fn call_text(tool: &str, args: &Map<String, Value>) -> String {
    format!(
        "mcp__overbridge__{tool} {}",
        serde_json::to_string(args).unwrap_or_default()
    )
}

/// The `native-tools` block and who is asking. `loaded`: this session's tool server runs, so a ban cannot strand the agent.
#[derive(Debug, Clone, Copy)]
pub struct Policy<'a> {
    pub mode: NativeMode,
    /// CLI forms (`status`, `item view`) or tool names that stay allowed through Bash.
    pub allow: &'a [String],
    pub who: Who,
    pub loaded: bool,
}

/// What to do about a command's `overbridge` calls.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdict {
    /// Refuse the call, with this.
    pub block: Option<String>,
    /// Let it run and tell the agent this.
    pub advice: Option<String>,
}

/// The tool calls that replace each recognised `overbridge` invocation (the words after the program), apart from the allowed ones.
fn replacements(invocations: &[Vec<String>], policy: &Policy<'_>) -> Vec<String> {
    let mut out = Vec::new();

    for words in invocations {
        let Some(first) = words.first() else {
            continue;
        };

        if NATIVE.stays_shell.contains(first) {
            continue;
        }

        let Some(state) = spec_for(words) else {
            continue;
        };
        let Ok(args) = to_args(state, words.get(state.cli.len()..).unwrap_or_default()) else {
            continue;
        };
        let may = match state.scope {
            Scope::Any => true,
            Scope::Workspace => policy.who == Who::Workspace,
            Scope::Orchestrator => policy.who == Who::Orchestrator,
        };

        if !may
            || policy
                .allow
                .iter()
                .any(|arg| *arg == state.cli.join(" ") || *arg == state.tool)
        {
            continue;
        }

        out.push(call_text(&state.tool, &args));
    }

    out
}

/// Whether the orchestrator may call the tool `name` (without its `mcp__overbridge__` prefix): the table's `any` and `orchestrator` rows.
#[must_use]
pub fn orchestrator_may(name: &str) -> bool {
    NATIVE
        .tools
        .iter()
        .any(|state| state.tool == name && matches!(state.scope, Scope::Any | Scope::Orchestrator))
}

/// `nativeVerdict`: what to do about the `overbridge` invocations of a command under `policy`.
#[must_use]
pub fn verdict(invocations: &[Vec<String>], policy: &Policy<'_>) -> Verdict {
    if policy.mode == NativeMode::Off {
        return Verdict::default();
    }

    let calls = replacements(invocations, policy);

    if calls.is_empty() {
        return Verdict::default();
    }

    let how = format!(
        "call the native tool, not the CLI through Bash: {}. It returns the result directly (JSON where the CLI printed JSON), so there is nothing to quote or pipe to jq.",
        calls.join("; ")
    );

    match (policy.mode, policy.loaded) {
        (NativeMode::Ban, true) => Verdict {
            block: Some(format!(
                "{how} (overbridge check and overbridge shell stay Bash; the user can keep a form in Bash with native-tools.allow in config.yml)"
            )),
            advice: None,
        },
        (NativeMode::Ban, false) => Verdict {
            block: None,
            advice: Some(format!(
                "{how} This session did not load the tools (it started before they existed): relaunch it with overbridge relaunch to get them."
            )),
        },
        _ => Verdict {
            block: None,
            advice: Some(how),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
    }

    fn policy(mode: NativeMode, loaded: bool, allow: &[String]) -> Policy<'_> {
        Policy {
            mode,
            allow,
            who: Who::Workspace,
            loaded,
        }
    }

    #[test]
    fn the_table_is_embedded() {
        assert!(NATIVE.tools.len() > 50, "{} tools", NATIVE.tools.len());
        assert_eq!(NATIVE.stays_shell, vec!["check", "shell"]);
    }

    #[rstest]
    #[case("status", r"mcp__overbridge__status {}")]
    #[case("status --all", r#"mcp__overbridge__status {"all":true}"#)]
    #[case("status -a --json", r#"mcp__overbridge__status {"all":true}"#)]
    #[case("item view 12", r#"mcp__overbridge__item_view {"id":"12"}"#)]
    #[case("pr checks --pr 12", r#"mcp__overbridge__pr_checks {"pr":"12"}"#)]
    #[case("item view -- -5", r#"mcp__overbridge__item_view {"id":"-5"}"#)]
    #[case(
        "pr checks --pr=12 app",
        r#"mcp__overbridge__pr_checks {"repo":"app","pr":"12"}"#
    )]
    fn a_call_names_the_tool_call_that_replaces_it(#[case] cmd: &str, #[case] call: &str) {
        let got = verdict(&[words(cmd)], &policy(NativeMode::Nudge, true, &[]));

        assert_eq!(
            got.advice,
            Some(format!(
                "call the native tool, not the CLI through Bash: {call}. It returns the result directly (JSON where the CLI printed JSON), so there is nothing to quote or pipe to jq."
            ))
        );
        assert_eq!(got.block, None);
    }

    #[test]
    fn a_ban_with_the_server_loaded_blocks_and_one_without_only_advises() {
        let calls = [words("status")];
        let how = "call the native tool, not the CLI through Bash: mcp__overbridge__status {}. It returns the result directly (JSON where the CLI printed JSON), so there is nothing to quote or pipe to jq.";

        assert_eq!(
            verdict(&calls, &policy(NativeMode::Ban, true, &[])),
            Verdict {
                block: Some(format!(
                    "{how} (overbridge check and overbridge shell stay Bash; the user can keep a form in Bash with native-tools.allow in config.yml)"
                )),
                advice: None,
            }
        );
        assert_eq!(
            verdict(&calls, &policy(NativeMode::Ban, false, &[])),
            Verdict {
                block: None,
                advice: Some(format!(
                    "{how} This session did not load the tools (it started before they existed): relaunch it with overbridge relaunch to get them."
                )),
            }
        );
    }

    #[rstest]
    #[case::off(NativeMode::Off, "status")]
    #[case::stays_shell(NativeMode::Ban, "check -- just test")]
    #[case::shell(NativeMode::Ban, "shell -- ls")]
    #[case::planned(NativeMode::Ban, "top")]
    #[case::unmapped_flag(NativeMode::Ban, "status --nope")]
    #[case::orchestrator_only_for_a_workspace(NativeMode::Ban, "rm ws1")]
    #[case::no_words(NativeMode::Ban, "")]
    #[case::missing_required_word(NativeMode::Ban, "item view")]
    #[case::extra_word(NativeMode::Ban, "status extra")]
    #[case::flag_without_value(NativeMode::Ban, "pr checks --pr")]
    fn nothing_to_say(#[case] mode: NativeMode, #[case] cmd: &str) {
        let calls = if cmd.is_empty() {
            vec![Vec::new()]
        } else {
            vec![words(cmd)]
        };

        assert_eq!(
            verdict(&calls, &policy(mode, true, &[])),
            Verdict::default()
        );
    }

    #[test]
    fn an_allowed_form_or_tool_stays_in_bash() {
        let calls = [words("item view 3"), words("status")];
        let allow = ["item view".to_owned()];
        let got = verdict(&calls, &policy(NativeMode::Nudge, true, &allow));

        assert!(
            got.advice
                .as_deref()
                .is_some_and(|arg| arg.contains("status {}") && !arg.contains("item_view")),
            "{got:?}"
        );

        let by_tool = ["status".to_owned(), "item_view".to_owned()];

        assert_eq!(
            verdict(&calls, &policy(NativeMode::Nudge, true, &by_tool)),
            Verdict::default()
        );
    }

    #[test]
    fn a_longer_form_wins_and_several_calls_are_joined() {
        let got = verdict(
            &[
                words("pr status app"),
                words("local-review ready --summary x"),
            ],
            &policy(NativeMode::Nudge, true, &[]),
        );

        assert!(
            got.advice.as_deref().is_some_and(|arg| arg.contains(
                r#"mcp__overbridge__pr_status {"repo":"app"}; mcp__overbridge__local_review_ready {"summary":"x"}"#
            )),
            "{got:?}"
        );
    }
}
