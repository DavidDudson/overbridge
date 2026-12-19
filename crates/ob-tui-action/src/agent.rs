//! The verbs that reach a workspace's agent and its lifecycle: `agent.send`, `workspace.icebox` and `workspace.thaw`.

use crate::verb::{ArgError, Args, Plan, Verb};

fn plan(words: &[&str], extra: Vec<String>) -> Plan {
    Plan {
        argv: words
            .iter()
            .map(|word| (*word).to_owned())
            .chain(extra)
            .collect(),
        env: vec![],
    }
}

fn send(args: Args<'_>) -> Result<Plan, ArgError> {
    let ws = args.name("ws")?.to_owned();
    let text = args.text("text")?;

    // the text is the one argument after the workspace; the CLI reads a lone `--` as the end of options, so it can never be one
    Ok(plan(&["send"], vec![ws, "--".to_owned(), text.to_owned()]))
}

fn icebox(args: Args<'_>) -> Result<Plan, ArgError> {
    let mut rest = vec![args.name("ws")?.to_owned()];

    if args.flag("dropWorktree") {
        rest.push("--drop-worktree".to_owned());
    }

    Ok(plan(&["icebox"], rest))
}

fn thaw(args: Args<'_>) -> Result<Plan, ArgError> {
    let mut rest = vec![args.name("ws")?.to_owned()];

    if let Some(prompt) = args.maybe_text("prompt")? {
        rest.extend(["--prompt".to_owned(), prompt.to_owned()]);
    }

    Ok(plan(&["thaw"], rest))
}

/// Type a message into the workspace's one agent session and submit it: `{ws, text}`.
pub(crate) const SEND: Verb = Verb {
    name: "agent.send",
    plan: send,
};

/// Park a workspace: `{ws, dropWorktree?}`.
pub(crate) const ICEBOX: Verb = Verb {
    name: "workspace.icebox",
    plan: icebox,
};

/// Bring a parked workspace back: `{ws, prompt?}`.
pub(crate) const THAW: Verb = Verb {
    name: "workspace.thaw",
    plan: thaw,
};

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::{Map, Value, json};

    use super::*;

    fn argv(verb: Verb, args: &Value) -> Result<Vec<String>, ArgError> {
        let map: Map<String, Value> = args.as_object().cloned().unwrap_or_default();

        (verb.plan)(Args::new(&map)).map(|found| found.argv)
    }

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn each_verb_becomes_its_cli_command() {
        assert_eq!(
            [
                argv(SEND, &json!({"ws": "w1", "text": "--force go"})),
                argv(ICEBOX, &json!({"ws": "w1", "dropWorktree": true})),
                argv(THAW, &json!({"ws": "w1", "prompt": "carry on"})),
            ],
            [
                Ok(words(&["send", "w1", "--", "--force go"])),
                Ok(words(&["icebox", "w1", "--drop-worktree"])),
                Ok(words(&["thaw", "w1", "--prompt", "carry on"])),
            ]
        );
    }

    #[test]
    fn a_workspace_that_could_read_as_a_flag_is_refused() {
        assert_eq!(
            [
                argv(SEND, &json!({"ws": "--x", "text": "hi"})),
                argv(ICEBOX, &json!({"ws": "-f"})),
                argv(THAW, &json!({})),
                argv(SEND, &json!({"ws": "w1"})),
            ],
            [
                Err(ArgError::NotName("ws")),
                Err(ArgError::NotName("ws")),
                Err(ArgError::Missing("ws")),
                Err(ArgError::Missing("text")),
            ]
        );
    }
}
