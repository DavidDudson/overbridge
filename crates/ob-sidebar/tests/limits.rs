//! The limit rows against what the TypeScript printed (`tests/golden/limits.json`, made by `tests/golden/record-limits.ts` under a zone five hours east of UTC).

#[cfg(test)]
mod cases {
    use ob_sidebar::{Hours, Limits, limit_rows};
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    #[test]
    fn limit_rows_match() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/limits.json")).expect("golden json");
        let offset_min = golden["offsetMin"].as_f64().expect("offset");
        let cases = golden["cases"].as_array().expect("cases");
        assert!(cases.len() >= 60, "the golden covers the grid");

        for case in cases {
            let limits: Option<Limits> =
                serde_json::from_value(case["limits"].clone()).expect("limits");
            let working = Some(&case["hours"]).filter(|hours| !hours.is_null());
            let width = usize::try_from(case["width"].as_u64().expect("width")).expect("width");
            let now = case["now"].as_f64().expect("now");
            let rows = limit_rows(
                limits.as_ref(),
                width,
                now,
                Hours {
                    working,
                    offset_min,
                },
            );

            assert_eq!(
                serde_json::to_value(&rows).expect("rows"),
                case["rows"],
                "rows of {case}"
            );
        }
    }
}
