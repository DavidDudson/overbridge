//! The envelope and the reply.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// One action a frontend asks of the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    /// The envelope version the sender speaks ([`crate::SCHEMA_VERSION`]).
    pub schema: u32,
    /// The verb, such as `proposal.decide`.
    pub action: String,
    /// What the verb takes.
    #[serde(default)]
    pub args: Map<String, Value>,
    /// Names this action: a repeat of the key returns the first result and runs nothing. Two frontends that derive the same key from what
    /// they both show cause one effect.
    pub idempotency_key: String,
    /// Who asks, for the log.
    pub client_id: String,
}

/// How an action ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// The command exited 0.
    Done,
    /// The command failed, timed out or could not start; `error` says why.
    Failed,
}

/// What the daemon answers once the action has ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    /// The idempotency key of the request.
    pub id: String,
    pub status: Status,
    /// The command's exit code, when it ran to the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    /// The end of the command's output.
    #[serde(default)]
    pub output: String,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_request_reads_the_camel_case_envelope() {
        let got: Request = serde_json::from_value(json!({
            "schema": 1, "action": "a.b", "args": { "id": "3" }, "idempotencyKey": "k", "clientId": "tui"
        }))
        .expect("parses");

        assert_eq!(
            (got.action, got.idempotency_key, got.args.get("id").cloned()),
            ("a.b".to_owned(), "k".to_owned(), Some(json!("3")))
        );
    }

    #[test]
    fn a_reply_leaves_out_what_is_unset() {
        let reply = Reply {
            id: "k".to_owned(),
            status: Status::Done,
            exit: Some(0),
            output: String::new(),
            error: None,
        };

        assert_eq!(
            serde_json::to_value(&reply).unwrap_or_default(),
            json!({ "id": "k", "status": "done", "exit": 0, "output": "" })
        );
    }

    #[test]
    fn a_request_with_an_unknown_field_is_refused() {
        let got = serde_json::from_value::<Request>(json!({
            "schema": 1, "action": "a", "idempotencyKey": "k", "clientId": "c", "extra": 1
        }));

        assert!(got.is_err(), "unknown fields are refused");
    }
}
