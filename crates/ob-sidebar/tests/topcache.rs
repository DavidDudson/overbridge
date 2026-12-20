//! The top cache file's checks against the TypeScript (`tests/golden/topcache.json`, made by `tests/golden/record-topcache.ts`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{FileText, read_top_cache, top_cache_fault};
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

    #[test]
    fn a_file_reads_as_a_cache_or_the_empty_one_with_a_reason() {
        let table = [
            (FileText::Missing, None),
            (
                FileText::Unreadable("EACCES".to_owned()),
                Some("top cache: EACCES"),
            ),
            (
                FileText::Text("[]".to_owned()),
                Some("top cache: expected a mapping, got an array"),
            ),
            (
                FileText::Text("{\"links\":[],\"at\":5,\"title\":3}".to_owned()),
                Some("top cache: title is a number"),
            ),
        ];

        for (file, fault) in table {
            let (cache, found) = read_top_cache(&file);

            assert_eq!(
                (found.as_deref(), cache.links.len()),
                (fault, 0),
                "for {file:?}"
            );
        }
    }

    #[test]
    fn a_good_file_keeps_what_the_card_reads() {
        let text =
            "{\"links\":[],\"at\":7,\"headline\":\"ENG-1 x\",\"priorityIcon\":\"P\",\"extra\":1}";
        let (cache, fault) = read_top_cache(&FileText::Text(text.to_owned()));

        assert_eq!(
            (
                fault,
                cache.at,
                cache.head.headline.as_deref(),
                cache.priority_icon.as_deref()
            ),
            (None, Some(7.0), Some("ENG-1 x"), Some("P"))
        );
    }

    #[test]
    fn broken_json_is_a_fault_not_a_panic() {
        let (_, fault) = read_top_cache(&FileText::Text("{".to_owned()));

        assert_eq!(
            fault.is_some_and(|why| why.starts_with("top cache: ")),
            true
        );
    }
}
