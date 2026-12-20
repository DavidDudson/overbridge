//! The gauge, receipt and tooling readers against the TypeScript (`tests/golden/meters.json`, made by `tests/golden/record-meters.ts`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{gauge_of, receipt_of, tooling_running};
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    #[test]
    fn gauges_and_receipts_match() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/meters.json")).expect("golden json");
        let now = golden["now"].as_f64().expect("now");

        for case in golden["cases"].as_array().expect("cases") {
            let turn = (!case["turn"].is_null()).then_some(&case["turn"]);
            let gauge = gauge_of(&case["context"], turn, now).map_or(
                Value::Null,
                |found| json!({ "pct": found.pct, "compacted": found.compacted }),
            );
            let receipt = turn.and_then(receipt_of).map_or(
                Value::Null,
                |found| json!({ "ms": found.ms, "edits": found.edits, "errors": found.errors }),
            );

            assert_eq!(gauge, case["gauge"], "gauge of {case}");
            assert_eq!(
                receipt.get("ms").and_then(Value::as_f64),
                case["receipt"].get("ms").and_then(Value::as_f64),
                "receipt ms of {case}"
            );
            assert_eq!(
                (receipt.get("edits"), receipt.get("errors")),
                (case["receipt"].get("edits"), case["receipt"].get("errors")),
                "receipt of {case}"
            );
        }
    }

    #[test]
    fn tooling_matches() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/meters.json")).expect("golden json");

        for case in golden["tooling"].as_array().expect("tooling") {
            let ages: Vec<f64> = case["ages"]
                .as_array()
                .expect("ages")
                .iter()
                .filter_map(Value::as_f64)
                .collect();

            assert_eq!(
                tooling_running(&ages),
                case["running"].as_bool().expect("running"),
                "tooling of {case}"
            );
        }
    }
}
