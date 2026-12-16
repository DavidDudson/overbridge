//! The guard's `native-tools` rule: an `overbridge` call in Bash that has a native tool is refused or advised, naming the tool call that
//! replaces it. Port of `nativeVerdict`, `adviceFor`, `specFor` and `toArgs` in `src/native-tools.ts`. The table is
//! `proto/native-tools.json`, written from the TypeScript one by `overbridge native-tools json` (`test/native-tools-cmd.test.ts` fails when it is stale), so the two cannot drift.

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
    alias: Option<String>,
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

fn strings(value: Option<&Value>) -> Vec<String> {
    value.and_then(Value::as_array).map_or_default(|items| {
        items
            .iter()
            .filter_map(|spec| spec.as_str().map(str::to_owned))
            .collect()
    })
}

fn flag_of(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn name_of(value: &Value) -> String {
    value
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn spec_of(value: &Value) -> Option<Spec> {
    let scope = match value.get("scope")?.as_str()? {
        "any" => Scope::Any,
        "workspace" => Scope::Workspace,
        "orchestrator" => Scope::Orchestrator,
        _ => return None,
    };

    Some(Spec {
        tool: value.get("tool")?.as_str()?.to_owned(),
        cli: strings(value.get("cli")),
        alias: value
            .get("alias")
            .and_then(Value::as_str)
            .map(str::to_owned),
        positionals: value
            .get("positionals")?
            .as_array()?
            .iter()
            .map(|positional| Positional {
                name: name_of(positional),
                required: flag_of(positional, "required"),
                rest: flag_of(positional, "rest"),
                text: flag_of(positional, "text"),
            })
            .collect(),
        flags: value
            .get("flags")?
            .as_array()?
            .iter()
            .map(|flag| Flag {
                name: name_of(flag),
                boolean: flag.get("type").and_then(Value::as_str) == Some("boolean"),
            })
            .collect(),
        json: flag_of(value, "json"),
        scope,
    })
}

/// The table; empty when the embedded file does not parse (a test fails then, and no call is advised).
static NATIVE: LazyLock<Table> = LazyLock::new(|| {
    let Ok(value) = serde_json::from_str::<Value>(TABLE) else {
        return Table::default();
    };

    Table {
        tools: value
            .get("tools")
            .and_then(Value::as_array)
            .map_or_default(|items| items.iter().filter_map(spec_of).collect()),
        stays_shell: value
            .get("staysShell")
            .and_then(Value::as_array)
            .map_or_default(|items| {
                items
                    .iter()
                    .filter_map(|spec| spec.get("cli").and_then(Value::as_str).map(str::to_owned))
                    .collect()
            }),
    }
});

/// The spec for the CLI words (after `overbridge`), the longest prefix first, the earlier row on a tie.
fn spec_for(words: &[String]) -> Option<&'static Spec> {
    let first = words.first();
    let mut best: Option<&'static Spec> = None;

    for spec in &NATIVE.tools {
        let hit = spec.cli.iter().enumerate().all(|(idx, word)| {
            (idx == 0 && spec.alias.is_some() && spec.alias.as_ref() == first)
                || words.get(idx) == Some(word)
        });

        if hit && best.is_none_or(|right| spec.cli.len() > right.cli.len()) {
            best = Some(spec);
        }
    }

    best
}

/// The flag `name` names; `-a` is `--all`.
fn flag_named<'s>(spec: &'s Spec, name: &str) -> Option<&'s Flag> {
    let find = |num: &str| spec.flags.iter().find(|flag| flag.name == num);

    find(name).or_else(|| if name == "a" { find("all") } else { None })
}

/// Why `rest` could not become tool arguments, or the arguments, in the order `toArgs` builds them: positionals, then flags as typed.
fn to_args(spec: &Spec, rest: &[String]) -> Result<Map<String, Value>, String> {
    let mut args = Map::new();
    let mut flagged = Map::new();
    let mut words: Vec<String> = Vec::new();
    let mut idx = 0;

    while let Some(word) = rest.get(idx) {
        if word == "--" {
            words.extend(rest.iter().skip(idx + 1).cloned());
            break;
        }

        if !word.starts_with('-') || word == "-" {
            words.push(word.clone());
            idx += 1;
            continue;
        }

        let (raw, inline) = match word.split_once('=') {
            Some((raw, inline)) => (raw, Some(inline)),
            None => (word.as_str(), None),
        };
        let name = raw
            .strip_prefix("--")
            .or_else(|| raw.strip_prefix('-'))
            .unwrap_or(raw);
        let found = flag_named(spec, name);

        if name == "json" && spec.json {
            idx += 1;
            continue;
        }

        let Some(flag) = found else {
            return Err(format!("the flag {raw} has no tool argument"));
        };

        if flag.boolean {
            flagged.insert(flag.name.clone(), Value::Bool(true));
            idx += 1;
            continue;
        }

        let value = inline.or_else(|| {
            idx += 1;
            rest.get(idx).map(String::as_str)
        });

        let Some(value) = value else {
            return Err(format!("{raw} needs a value"));
        };

        flagged.insert(flag.name.clone(), Value::String(value.to_owned()));
        idx += 1;
    }

    let required = spec.positionals.iter().filter(|pos| pos.required).count();
    let optional = spec
        .positionals
        .len()
        .saturating_sub(required)
        .min(words.len().saturating_sub(required));
    let mut used = 0;
    let mut skip_optional = spec.positionals.len() - required - optional;

    for positional in &spec.positionals {
        if !positional.required && skip_optional > 0 {
            skip_optional -= 1;
            continue;
        }

        if positional.rest {
            let tail = words
                .iter()
                .skip(used)
                .cloned()
                .map(Value::String)
                .collect();

            args.insert(positional.name.clone(), Value::Array(tail));
            used = words.len();
        } else if positional.text {
            let text = words
                .iter()
                .skip(used)
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");

            args.insert(positional.name.clone(), Value::String(text));
            used = words.len();
        } else if let Some(word) = words.get(used) {
            args.insert(positional.name.clone(), Value::String(word.clone()));
            used += 1;
        } else if positional.required {
            return Err(format!("missing {}", positional.name));
        }
    }

    if used < words.len() {
        return Err(format!(
            "extra words {}",
            words
                .iter()
                .skip(used)
                .cloned()
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }

    for (key, val) in flagged {
        args.insert(key, val);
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
pub struct NativeVerdict {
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

        let Some(spec) = spec_for(words) else {
            continue;
        };
        let Ok(args) = to_args(spec, words.get(spec.cli.len()..).unwrap_or_default()) else {
            continue;
        };
        let may = match spec.scope {
            Scope::Any => true,
            Scope::Workspace => policy.who == Who::Workspace,
            Scope::Orchestrator => policy.who == Who::Orchestrator,
        };

        if !may
            || policy
                .allow
                .iter()
                .any(|items| *items == spec.cli.join(" ") || *items == spec.tool)
        {
            continue;
        }

        out.push(call_text(&spec.tool, &args));
    }

    out
}

/// Whether the orchestrator may call the tool `name` (without its `mcp__overbridge__` prefix): the table's `any` and `orchestrator` rows.
#[must_use]
pub fn orchestrator_may(name: &str) -> bool {
    NATIVE
        .tools
        .iter()
        .any(|spec| spec.tool == name && matches!(spec.scope, Scope::Any | Scope::Orchestrator))
}

/// `nativeVerdict`: what to do about the `overbridge` invocations of a command under `policy`.
#[must_use]
pub fn verdict(invocations: &[Vec<String>], policy: &Policy<'_>) -> NativeVerdict {
    if policy.mode == NativeMode::Off {
        return NativeVerdict::default();
    }

    let calls = replacements(invocations, policy);

    if calls.is_empty() {
        return NativeVerdict::default();
    }

    let how = format!(
        "call the native tool, not the CLI through Bash: {}. It returns the result directly (JSON where the CLI printed JSON), so there is nothing to quote or pipe to jq.",
        calls.join("; ")
    );

    match (policy.mode, policy.loaded) {
        (NativeMode::Ban, true) => NativeVerdict {
            block: Some(format!(
                "{how} (overbridge check and overbridge shell stay Bash; the user can keep a form in Bash with native-tools.allow in config.yml)"
            )),
            advice: None,
        },
        (NativeMode::Ban, false) => NativeVerdict {
            block: None,
            advice: Some(format!(
                "{how} This session did not load the tools (it started before they existed): relaunch it with overbridge relaunch to get them."
            )),
        },
        _ => NativeVerdict {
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
    #[case("pr-checks --pr 12", r#"mcp__overbridge__pr_checks {"pr":"12"}"#)]
    #[case("item view -- -5", r#"mcp__overbridge__item_view {"id":"-5"}"#)]
    #[case(
        "pr-checks --pr=12 app",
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
            NativeVerdict {
                block: Some(format!(
                    "{how} (overbridge check and overbridge shell stay Bash; the user can keep a form in Bash with native-tools.allow in config.yml)"
                )),
                advice: None,
            }
        );
        assert_eq!(
            verdict(&calls, &policy(NativeMode::Ban, false, &[])),
            NativeVerdict {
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
    #[case::flag_without_value(NativeMode::Ban, "pr-checks --pr")]
    fn nothing_to_say(#[case] mode: NativeMode, #[case] cmd: &str) {
        let calls = if cmd.is_empty() {
            vec![Vec::new()]
        } else {
            vec![words(cmd)]
        };

        assert_eq!(
            verdict(&calls, &policy(mode, true, &[])),
            NativeVerdict::default()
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
                .is_some_and(|items| items.contains("status {}") && !items.contains("item_view")),
            "{got:?}"
        );

        let by_tool = ["status".to_owned(), "item_view".to_owned()];

        assert_eq!(
            verdict(&calls, &policy(NativeMode::Nudge, true, &by_tool)),
            NativeVerdict::default()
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
            got.advice.as_deref().is_some_and(|items| items.contains(
                r#"mcp__overbridge__pr_status {"repo":"app"}; mcp__overbridge__local_review_ready {"summary":"x"}"#
            )),
            "{got:?}"
        );
    }
}
