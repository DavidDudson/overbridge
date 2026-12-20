//! The requests pane's verbs: `request.approve` and `request.deny`.

use crate::verb::{ArgError, Args, Plan, Verb};

fn decide(verdict: &str, args: Args<'_>) -> Result<Plan, ArgError> {
    let id = args.name("id")?;
    let digest = args.name("digest")?;

    Ok(Plan {
        argv: ["request", "decide", verdict, id, digest]
            .map(str::to_owned)
            .to_vec(),
        env: vec![],
    })
}

fn approve(args: Args<'_>) -> Result<Plan, ArgError> {
    let verdict = if args.flag("workspace") {
        "workspace"
    } else {
        "approve"
    };

    decide(verdict, args)
}

fn deny(args: Args<'_>) -> Result<Plan, ArgError> {
    decide("deny", args)
}

/// Run the request exactly as the digest says it was shown: `{id, digest, workspace?}`.
pub(crate) const APPROVE: Verb = Verb {
    name: "request.approve",
    plan: approve,
};

/// Deny the request the digest names: `{id, digest}`.
pub(crate) const DENY: Verb = Verb {
    name: "request.deny",
    plan: deny,
};

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::{Map, Value, json};

    use super::*;

    fn plan(verb: Verb, args: &Value) -> Result<Vec<String>, ArgError> {
        let map: Map<String, Value> = args.as_object().cloned().unwrap_or_default();

        (verb.plan)(Args::new(&map)).map(|found| found.argv)
    }

    #[test]
    fn a_decision_names_the_request_and_the_digest_that_was_shown() {
        let args = json!({"id": "0e1b", "digest": "ab12"});

        assert_eq!(
            [
                plan(APPROVE, &args),
                plan(
                    APPROVE,
                    &json!({"id": "0e1b", "digest": "ab12", "workspace": true})
                ),
                plan(DENY, &args),
            ],
            [
                Ok(["request", "decide", "approve", "0e1b", "ab12"]
                    .map(str::to_owned)
                    .to_vec()),
                Ok(["request", "decide", "workspace", "0e1b", "ab12"]
                    .map(str::to_owned)
                    .to_vec()),
                Ok(["request", "decide", "deny", "0e1b", "ab12"]
                    .map(str::to_owned)
                    .to_vec()),
            ]
        );
    }

    #[test]
    fn a_request_without_its_digest_is_refused_before_anything_runs() {
        assert_eq!(
            [
                plan(APPROVE, &json!({"id": "0e1b"})),
                plan(DENY, &json!({"id": "--x", "digest": "ab12"})),
            ],
            [
                Err(ArgError::Missing("digest")),
                Err(ArgError::NotName("id"))
            ]
        );
    }
}
