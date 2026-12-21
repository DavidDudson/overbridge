//! Why a state record cannot be trusted, against the TypeScript (`tests/golden/staterec.json`, frozen: the TypeScript that recorded it is gone).

#[cfg(test)]
mod cases {
    use ob_sidebar::workspace_fault;
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    #[test]
    fn faults_match() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/staterec.json")).expect("golden json");

        for case in golden["cases"].as_array().expect("cases") {
            let raw = (case["missing"] != true).then_some(&case["raw"]);

            assert_eq!(
                workspace_fault(raw).map_or(Value::Null, Value::from),
                case["fault"],
                "fault of {case}"
            );
        }
    }
}
