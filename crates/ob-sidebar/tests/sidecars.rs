//! The priority, pressure and proposal files against the TypeScript (`tests/golden/sidecars.json`, made by `tests/golden/record-sidecars.ts`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{asleep_workspaces, pending_proposals, stuck_workspaces};
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/sidecars.json")).expect("golden json")
    }

    fn names(value: &Value) -> Vec<String> {
        value
            .as_array()
            .expect("names")
            .iter()
            .map(|name| name.as_str().expect("name").to_owned())
            .collect()
    }

    #[test]
    fn stuck_and_asleep_match() {
        let golden = golden();

        for case in golden["reports"].as_array().expect("reports") {
            assert_eq!(
                stuck_workspaces(&case["raw"])
                    .into_iter()
                    .collect::<Vec<_>>(),
                names(&case["stuck"]),
                "stuck of {case}"
            );
        }

        for case in golden["sleeping"].as_array().expect("sleeping") {
            assert_eq!(
                asleep_workspaces(&case["raw"])
                    .into_iter()
                    .collect::<Vec<_>>(),
                names(&case["asleep"]),
                "asleep of {case}"
            );
        }
    }

    #[test]
    fn pending_proposals_match() {
        for case in golden()["batches"].as_array().expect("batches") {
            assert_eq!(
                u64::try_from(pending_proposals(&case["raw"])).expect("count"),
                case["pending"].as_u64().expect("pending"),
                "pending of {case}"
            );
        }
    }
}
