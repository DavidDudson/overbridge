//! The query and search text the PR list builds, replayed over `tests/fixtures/prlist.json`.

use ob_provider_github_run::{
    PROBE_QUERY, Probe, combined_signature, mention_query, page_size_for, review_search_string,
    search_query,
};
use pretty_assertions::assert_eq;
use serde_json::Value;

fn text() -> Value {
    serde_json::from_str::<Value>(include_str!("../fixtures/prlist.json"))
        .unwrap_or_default()
        .get("text")
        .cloned()
        .unwrap_or_default()
}

#[test]
fn the_probe_query_and_combined_signature_are_the_typescript_text() {
    let text = text();
    let probes = [
        Probe {
            signature: "a".into(),
            count: 1,
            found: Vec::new(),
        },
        Probe {
            signature: "b\nc".into(),
            count: 2,
            found: Vec::new(),
        },
    ];

    assert_eq!(PROBE_QUERY, text["probeQuery"].as_str().unwrap());
    assert_eq!(
        combined_signature(&probes),
        text["combined"].as_str().unwrap()
    );
}

#[test]
fn mention_queries_are_the_typescript_text() {
    for case in text()["mentionQuery"].as_array().unwrap() {
        let count = usize::try_from(case["count"].as_u64().unwrap()).unwrap();

        assert_eq!(mention_query(count), case["expected"].as_str().unwrap());
    }
}

#[test]
fn search_queries_are_the_typescript_text() {
    for case in text()["searchQuery"].as_array().unwrap() {
        let orgs: Vec<String> = serde_json::from_value(case["orgs"].clone()).unwrap();

        assert_eq!(search_query(&orgs), case["expected"].as_str().unwrap());
    }
}

#[test]
fn review_search_strings_are_the_typescript_text() {
    for case in text()["searchString"].as_array().unwrap() {
        assert_eq!(
            review_search_string(case["login"].as_str().unwrap(), case["org"].as_str()),
            case["expected"].as_str().unwrap()
        );
    }
}

#[test]
fn page_sizes_are_the_typescript_ones() {
    for case in text()["pageSizes"].as_array().unwrap() {
        let count = usize::try_from(case["count"].as_u64().unwrap()).unwrap();
        let expected = usize::try_from(case["expected"].as_u64().unwrap()).unwrap();

        assert_eq!(page_size_for(count), expected);
    }
}
