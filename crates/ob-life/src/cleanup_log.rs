//! The cleanup log in `state.json`: one record per finished background removal, which every sidebar lists (`recordCleanup` and
//! `appendCleanup` of `src/cleanup-log.ts`).

use std::path::Path;

use serde_json::{Value, json};

use crate::failure::Failure;
use crate::rm_types::{RemoveError, from_failure};
use crate::state::update_state;

/// Records kept in state; older ones drop off (`CLEANUP_LOG_LIMIT`).
const CLEANUP_LOG_LIMIT: usize = 20;

/// How a finished removal ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The workspace is gone.
    Removed,
    /// The removal failed and the workspace came back.
    Failed,
}

impl Outcome {
    const fn word(self) -> &'static str {
        match self {
            Self::Removed => "removed",
            Self::Failed => "failed",
        }
    }
}

/// One finished removal, as the sidebar lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupRecord {
    pub ws: String,
    /// The sidebar label the workspace had, since its top cache goes with it.
    pub label: String,
    pub at_ms: u64,
    pub outcome: Outcome,
    /// What removed it, as the removal's mark in state says: `cleanup`, `merged`, `session-ended`, `kill`, `watching` or `paused`.
    pub cause: String,
    /// The progress stage the work had reached, when it is known.
    pub stage: Option<String>,
    /// `open` or `merged`, when the PRs are known.
    pub pr: Option<String>,
}

impl CleanupRecord {
    fn to_value(&self) -> Value {
        let mut found = json!({
            "ws": self.ws,
            "label": self.label,
            "atMs": self.at_ms,
            "outcome": self.outcome.word(),
            "cause": self.cause,
        });

        if let Some(fields) = found.as_object_mut() {
            if let Some(stage) = &self.stage {
                fields.insert("stage".to_owned(), Value::from(stage.as_str()));
            }
            if let Some(pr) = &self.pr {
                fields.insert("pr".to_owned(), Value::from(pr.as_str()));
            }
        }

        found
    }
}

/// `log` with `record` added, newest last, capped at [`CLEANUP_LOG_LIMIT`].
pub(crate) fn append(mut log: Vec<Value>, record: Value) -> Vec<Value> {
    log.push(record);
    let over = log.len().saturating_sub(CLEANUP_LOG_LIMIT);

    log.split_off(over)
}

/// Add `record` to the cleanup log in `<meta>/state.json`, under the state lock.
///
/// # Errors
/// [`RemoveError::Failed`] when the state cannot be read or written, or its `cleanups` is not a list.
pub fn record_cleanup(meta: &Path, record: &CleanupRecord) -> Result<(), RemoveError> {
    update_state(meta, |state| {
        let root = state
            .as_object_mut()
            .ok_or_else(|| Failure::say("state.json is not a mapping"))?;
        let log = match root.get("cleanups") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(list)) => list.clone(),
            Some(Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_)) => {
                return Err(Failure::say("state.json: cleanups is not a list"));
            }
        };

        root.insert(
            "cleanups".to_owned(),
            Value::Array(append(log, record.to_value())),
        );

        Ok(())
    })
    .map_err(from_failure)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_log_keeps_the_newest_twenty_with_the_newest_last() {
        let log: Vec<Value> = (0..CLEANUP_LOG_LIMIT).map(|index| json!(index)).collect();
        let grown = append(log, json!("new"));

        assert_eq!(grown.len(), CLEANUP_LOG_LIMIT);
        assert_eq!(grown.first(), Some(&json!(1)));
        assert_eq!(grown.last(), Some(&json!("new")));
    }

    #[test]
    fn a_record_lists_its_keys_in_the_order_typescript_writes_them() {
        let record = CleanupRecord {
            ws: "w1".to_owned(),
            label: "x".to_owned(),
            at_ms: 5,
            outcome: Outcome::Removed,
            cause: "kill".to_owned(),
            stage: Some("ci".to_owned()),
            pr: Some("open".to_owned()),
        };

        assert_eq!(
            record.to_value().to_string(),
            r#"{"ws":"w1","label":"x","atMs":5,"outcome":"removed","cause":"kill","stage":"ci","pr":"open"}"#
        );
    }
}
