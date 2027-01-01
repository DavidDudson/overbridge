//! Starting a workspace past `max-workspaces` asks the user first.

use ob_shellview::Vocabulary;
use std::collections::BTreeSet;
use std::path::Path;

use ob_fs::capacity::{Setting, active, limit};
use ob_proto::hook;
use ob_shellview::split_command;
use serde_json::{Map, Value};

const START_TOOL: &str = "mcp__overbridge__start";
const TASK_PREFIX: &str = "task/";

/// What a `start` or `new` call opens.
#[derive(Debug, Default, PartialEq, Eq)]
struct Opening {
    repos: Vec<String>,
    /// Work items that each get a workspace unless one holds them already.
    items: Vec<String>,
    /// Workspaces opened for no item: a task, a stack or `new`.
    bare: usize,
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(word) => Some(word.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
    }
}

fn of_tool(input: &Map<String, Value>) -> Option<Opening> {
    let on = |key: &str| input.get(key) == Some(&Value::Bool(true));

    if on("here") {
        return None;
    }
    let repos = input.get("repo").and_then(text).into_iter().collect();
    let items: Vec<String> = match input.get("ids") {
        Some(Value::Array(ids)) => ids.iter().filter_map(text).collect(),
        Some(other) => text(other)
            .into_iter()
            .flat_map(|ids| ids.split(',').map(str::to_owned).collect::<Vec<_>>())
            .collect(),
        None => Vec::new(),
    };

    Some(if on("stack") || items.is_empty() {
        Opening {
            repos,
            items: Vec::new(),
            bare: 1,
        }
    } else {
        Opening {
            repos,
            items,
            bare: 0,
        }
    })
}

/// The `start` options that take the next word as their value.
const VALUED: [&str; 8] = [
    "--prompt",
    "--task",
    "--name",
    "--agent",
    "--jobs",
    "--wait-seconds",
    "--stagger-seconds",
    "--base",
];

fn positionals(words: &[&str]) -> Vec<String> {
    words
        .iter()
        .scan(false, |is_value, word| {
            let skip = *is_value || word.starts_with("--");

            *is_value = !*is_value && VALUED.contains(word);
            Some((!skip).then(|| (*word).to_owned()))
        })
        .flatten()
        .collect()
}

/// The leading `overbridge start` or `overbridge new` of a Bash command.
fn of_command(command: &str) -> Option<Opening> {
    // a command the splitter refuses is still read word by word
    let split = split_command(command)
        .ok()
        .and_then(|commands| commands.into_iter().next())
        .unwrap_or_else(|| command.split_whitespace().map(str::to_owned).collect());
    let mut words = split.iter().map(String::as_str);

    if !matches!(words.next(), Some("overbridge" | "ws")) {
        return None;
    }
    match words.next()? {
        "new" => {
            let rest: Vec<&str> = words.collect();

            Some(Opening {
                repos: rest
                    .windows(2)
                    .filter(|pair| matches!(pair.first(), Some(&("-r" | "--repo"))))
                    .filter_map(|pair| pair.get(1).map(|repo| (*repo).to_owned()))
                    .collect(),
                items: Vec::new(),
                bare: 1,
            })
        }
        "start" => {
            let rest: Vec<&str> = words.collect();

            if rest.contains(&"--here") {
                return None;
            }
            let mut plain = positionals(&rest).into_iter();
            let repos = plain.next().into_iter().collect();
            let items: Vec<String> = plain.collect();
            let one = rest.contains(&"--stack") || items.is_empty();

            Some(Opening {
                repos,
                items: if one { Vec::new() } else { items },
                bare: usize::from(one),
            })
        }
        _ => None,
    }
}

/// The branch each workspace holds in `repo`, with the workspace's name.
fn branches<'state>(
    state: &'state Value,
    repo: &'state str,
) -> impl Iterator<Item = (&'state str, &'state str)> {
    state
        .get("workspaces")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(move |(ws, record)| {
            let branch = record.get("repos")?.get(repo)?.get("branch")?.as_str()?;

            Some((ws.as_str(), branch))
        })
}

/// `feat/383-x` holds item `383`.
fn holds(branch: &str, item: &str) -> bool {
    let item = item.rsplit('#').next().unwrap_or(item).to_ascii_lowercase();
    let last = branch
        .rsplit('/')
        .next()
        .unwrap_or(branch)
        .to_ascii_lowercase();

    last.strip_prefix(&item)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
}

/// How many workspaces `opening` adds: none for an item a workspace holds, or for the one a `task/` workspace moves to.
fn added(opening: &Opening, state: &Value, caller: Option<&str>, busy: &BTreeSet<String>) -> usize {
    let repo = opening.repos.first().map_or_default(String::as_str);
    let fresh = opening
        .items
        .iter()
        .filter(|item| {
            !branches(state, repo).any(|(ws, branch)| busy.contains(ws) && holds(branch, item))
        })
        .count();
    let rebinds = fresh == 1
        && opening.items.len() == 1
        && branches(state, repo)
            .any(|(ws, branch)| caller == Some(ws) && branch.starts_with(TASK_PREFIX));

    if rebinds {
        0
    } else {
        fresh.saturating_add(opening.bare)
    }
}

fn setting(root: &Path, vocabulary: Vocabulary) -> Setting {
    ob_config::load_root_layers(&root.join("config.yml"), vocabulary)
        .map_or(Setting::Dynamic, |layers| Setting::of(layers.to_json()))
}

/// Why this call needs the user's permission; `None` for every call that stays within the max.
#[must_use]
pub fn ask(
    input: &hook::Input,
    root: &Path,
    caller: Option<&str>,
    now_ms: u64,
    vocabulary: Vocabulary,
) -> Option<String> {
    let tool = input.tool_name.as_deref()?;
    let fields = input.tool_input.as_ref()?;
    let opening = match tool {
        START_TOOL => of_tool(fields)?,
        "Bash" => of_command(fields.get("command")?.as_str()?)?,
        _ => return None,
    };
    let meta = root.join(".overbridge");
    let repos: Vec<&str> = opening.repos.iter().map(String::as_str).collect();
    let limit = limit(&meta, setting(root, vocabulary), &repos)?;
    let state: Value = std::fs::read_to_string(meta.join("state.json"))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let busy = active(root, &meta, now_ms);
    let adding = added(&opening, &state, caller, &busy);
    let busy = busy.len();
    let after = u64::try_from(busy.saturating_add(adding)).unwrap_or(u64::MAX);

    (adding > 0 && after > limit.max).then(|| {
        format!(
            "overbridge: {busy} workspaces are active and this opens {adding} more. This machine runs {} well up to {} (ideal {}); past that, checks mostly wait in the queue.",
            repos.first().copied().unwrap_or("its repos"),
            limit.max,
            limit.ideal
        )
    })
}

/// Read by Claude's `PreToolUse` hook to raise the permission prompt.
#[must_use]
pub fn ask_output(reason: &str, context: Option<&str>) -> String {
    let mut out = Map::new();

    out.insert("hookEventName".into(), "PreToolUse".into());
    out.insert("permissionDecision".into(), "ask".into());
    out.insert("permissionDecisionReason".into(), reason.into());

    if let Some(context) = context.filter(|context| !context.is_empty()) {
        out.insert("additionalContext".into(), context.into());
    }

    serde_json::json!({ "hookSpecificOutput": out }).to_string()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::ask;

    /// Two active workspaces (`busy` on a task, `held` on item 7), and a `new` one that ran nothing.
    fn root(max: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tmp");
        let meta = dir.path().join(".overbridge");

        fs::create_dir_all(meta.join("check-queue")).expect("mkdir");
        fs::write(
            dir.path().join("config.yml"),
            format!("max-workspaces: {max}\n"),
        )
        .expect("write");
        fs::write(
            meta.join("state.json"),
            json!({ "workspaces": {
                "busy": { "repos": { "app": { "branch": "task/spike" } } },
                "held": { "repos": { "app": { "branch": "feat/7-x" } } },
                "idle": { "repos": { "app": { "branch": "feat/11-x" } } },
            }})
            .to_string(),
        )
        .expect("write");
        for ws in ["busy", "held"] {
            let ticket = json!({ "pid": 1, "ws": ws }).to_string();

            fs::write(meta.join("check-queue").join(format!("{ws}.json")), ticket).expect("write");
        }

        dir
    }

    #[rstest]
    #[case::under_the_max("3", "mcp__overbridge__start", json!({"repo": "app", "ids": [9]}), None, false)]
    #[case::past_the_max("2", "mcp__overbridge__start", json!({"repo": "app", "ids": [9]}), None, true)]
    #[case::many_count_each("3", "mcp__overbridge__start", json!({"repo": "app", "ids": "8,9"}), None, true)]
    #[case::a_stack_is_one("3", "mcp__overbridge__start", json!({"repo": "app", "ids": [8, 9], "stack": true}), None, false)]
    #[case::off("off", "mcp__overbridge__start", json!({"repo": "app", "ids": [9]}), None, false)]
    #[case::here("1", "mcp__overbridge__start", json!({"repo": "app", "ids": [9], "here": true}), None, false)]
    #[case::an_item_already_held("1", "mcp__overbridge__start", json!({"repo": "app", "ids": [7]}), None, false)]
    #[case::an_item_an_inactive_workspace_holds("2", "mcp__overbridge__start", json!({"repo": "app", "ids": [11]}), None, true)]
    #[case::values_before_the_ids("3", "Bash", json!({"command": "overbridge start app --many --jobs 2 8 9"}), None, true)]
    #[case::a_task_workspace_rebinds("2", "mcp__overbridge__start", json!({"repo": "app", "ids": [9]}), Some("busy"), false)]
    #[case::bash_start("2", "Bash", json!({"command": "overbridge start app 9 --prompt 'do 7'"}), None, true)]
    #[case::bash_new("2", "Bash", json!({"command": "overbridge new scratch -r app"}), None, true)]
    #[case::another_command("1", "Bash", json!({"command": "overbridge status"}), None, false)]
    fn only_a_start_past_the_max_asks(
        #[case] max: &str,
        #[case] tool: &str,
        #[case] fields: Value,
        #[case] caller: Option<&str>,
        #[case] asks: bool,
    ) {
        let dir = root(max);
        let input = serde_json::from_value(json!({ "tool_name": tool, "tool_input": fields }))
            .expect("input");

        assert_eq!(
            ask(
                &input,
                dir.path(),
                caller,
                4_000_000_000_000,
                ob_provider_all::PROVIDERS.vocabulary()
            )
            .is_some(),
            asks
        );
    }
}
