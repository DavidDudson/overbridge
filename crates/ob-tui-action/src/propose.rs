//! The review pane's verb: `proposal.decide`.

use crate::verb::{ArgError, Args, Plan, Verb};

/// The words a verdict may be; the rest is for the pane's own keys.
const VERDICTS: &[&str] = &["approve", "deny", "change"];

fn decide(args: Args<'_>) -> Result<Plan, ArgError> {
    let verdict = args.name("verdict")?;

    if !VERDICTS.contains(&verdict) {
        return Err(ArgError::NotName("verdict"));
    }
    let mut command: Vec<String> = ["propose-ui", "decide"]
        .into_iter()
        .map(str::to_owned)
        .chain([
            args.number("id")?.to_string(),
            args.number("rev")?.to_string(),
            verdict.to_owned(),
        ])
        .collect();

    if let Some(note) = args.maybe_text("note")? {
        command.extend(["--note".to_owned(), note.to_owned()]);
    }
    command.extend(["--ws".to_owned(), args.name("ws")?.to_owned()]);

    Ok(Plan {
        argv: command,
        env: vec![],
    })
}

/// Decide one proposal of a workspace's batch at its revision: `{ws, id, rev, verdict, note?}`.
pub(crate) const DECIDE: Verb = Verb {
    name: "proposal.decide",
    plan: decide,
};

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::{Map, Value, json};

    use super::*;

    fn plan(args: &Value) -> Result<Vec<String>, ArgError> {
        let map: Map<String, Value> = args.as_object().cloned().unwrap_or_default();

        decide(Args::new(&map)).map(|found| found.argv)
    }

    #[test]
    fn a_verdict_becomes_the_decide_command() {
        assert_eq!(
            plan(&json!({"ws": "w1", "id": 2, "rev": 3, "verdict": "change", "note": "-shorter"})),
            Ok([
                "propose-ui",
                "decide",
                "2",
                "3",
                "change",
                "--note",
                "-shorter",
                "--ws",
                "w1"
            ]
            .map(str::to_owned)
            .to_vec())
        );
    }

    #[test]
    fn a_bad_verdict_or_workspace_is_refused_before_anything_runs() {
        assert_eq!(
            [
                plan(&json!({"ws": "w1", "id": 2, "rev": 3, "verdict": "edit"})),
                plan(&json!({"ws": "--x", "id": 2, "rev": 3, "verdict": "deny"})),
                plan(&json!({"ws": "w1", "id": 2, "verdict": "deny"})),
            ],
            [
                Err(ArgError::NotName("verdict")),
                Err(ArgError::NotName("ws")),
                Err(ArgError::Missing("rev")),
            ]
        );
    }
}
