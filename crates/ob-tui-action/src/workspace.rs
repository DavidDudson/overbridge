//! The workspace verbs: `workspace.rm`.

use crate::verb::{ArgError, Args, Plan, Verb};

/// What a removal may be credited to; `kill` is the one that skips the unsaved-work check.
const CAUSES: &[&str] = &[
    "cleanup",
    "merged",
    "session-ended",
    "kill",
    "watching",
    "paused",
];

fn rm(args: Args<'_>) -> Result<Plan, ArgError> {
    let mut command: Vec<String> = ["rm", args.name("ws")?, "--begin"]
        .map(str::to_owned)
        .to_vec();

    if let Some(cause) = args.maybe_text("cause")? {
        if !CAUSES.contains(&cause) {
            return Err(ArgError::NotName("cause"));
        }
        command.extend(["--cause".to_owned(), cause.to_owned()]);
    }
    command.push("--landing".to_owned());
    command.push(
        if args.flag("ifFocused") {
            "if-focused"
        } else {
            "always"
        }
        .to_owned(),
    );

    if let Some(previous) = args.maybe_text("previous")? {
        command.extend(["--previous".to_owned(), previous.to_owned()]);
    }

    Ok(Plan {
        argv: command,
        env: vec![],
    })
}

/// Start removing a workspace and return: `{ws, cause?, ifFocused?, previous?}`.
pub(crate) const RM: Verb = Verb {
    name: "workspace.rm",
    plan: rm,
};

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::{Map, Value, json};

    use super::*;

    fn plan(args: &Value) -> Result<Vec<String>, ArgError> {
        let map: Map<String, Value> = args.as_object().cloned().unwrap_or_default();

        rm(Args::new(&map)).map(|found| found.argv)
    }

    #[test]
    fn a_removal_names_the_workspace_its_cause_and_where_the_user_lands() {
        assert_eq!(
            plan(&json!({"ws": "w1", "cause": "kill", "ifFocused": true, "previous": "w2"})),
            Ok([
                "rm",
                "w1",
                "--begin",
                "--cause",
                "kill",
                "--landing",
                "if-focused",
                "--previous",
                "w2"
            ]
            .map(str::to_owned)
            .to_vec())
        );
    }

    #[test]
    fn a_bad_workspace_or_cause_is_refused_before_anything_runs() {
        assert_eq!(
            [
                plan(&json!({"ws": "--force"})),
                plan(&json!({"ws": "w1", "cause": "whim"})),
                plan(&json!({})),
            ],
            [
                Err(ArgError::NotName("ws")),
                Err(ArgError::NotName("cause")),
                Err(ArgError::Missing("ws")),
            ]
        );
    }
}
