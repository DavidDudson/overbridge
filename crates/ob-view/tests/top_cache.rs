//! The top cache file's checks, against `tests/golden/topcache.json`.

#[cfg(test)]
mod cases {
    use ob_view::cache_shape::top_cache_fault;
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    #[test]
    fn faults_match() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/topcache.json")).expect("golden json");

        for case in golden["cases"].as_array().expect("cases") {
            assert_eq!(
                top_cache_fault(&case["raw"]).map_or(Value::Null, Value::from),
                case["fault"],
                "fault of {case}"
            );
        }
    }
}
