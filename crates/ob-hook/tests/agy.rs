//! Replays `proto/fixtures/agy/cases.json`, recorded from the TypeScript `fromAgy` and `agyToolDecision` by `tools/record-agy-fixtures.ts`.

use std::fs;

use ob_hook::agy::{from_agy, tool_decision};
use pretty_assertions::assert_eq;
use serde_json::Value;
use thiserror::Error;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../proto/fixtures/agy/cases.json"
);

#[derive(Debug, Error)]
enum FixtureError {
    #[error("cannot read the fixture: {0}")]
    Read(#[from] std::io::Error),
    #[error("the fixture is not JSON: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("the fixture lost a field")]
    Shape,
}

fn cases(key: &str) -> Result<Vec<Value>, FixtureError> {
    let all: Value = serde_json::from_str(&fs::read_to_string(FIXTURE)?)?;

    all.get(key)
        .and_then(Value::as_array)
        .cloned()
        .ok_or(FixtureError::Shape)
}

#[test]
fn translates_every_recorded_payload() -> Result<(), FixtureError> {
    let all = cases("translate")?;

    assert!(all.len() > 50, "the fixture lost its cases");

    for case in all {
        let raw = case.get("raw").ok_or(FixtureError::Shape)?;
        let want = case.get("out").ok_or(FixtureError::Shape)?;

        assert_eq!(&from_agy(raw), want, "raw={raw}");
    }

    Ok(())
}

#[test]
fn answers_in_agys_shape() -> Result<(), FixtureError> {
    for case in cases("decide")? {
        let reason = case.get("reason").and_then(Value::as_str);
        let want = case
            .get("text")
            .and_then(Value::as_str)
            .ok_or(FixtureError::Shape)?;

        assert_eq!(tool_decision(reason), want, "reason={reason:?}");
    }

    Ok(())
}
