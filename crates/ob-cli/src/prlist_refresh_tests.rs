use super::*;
use pretty_assertions::assert_eq;
use serde_json::json;

#[test]
fn a_cache_is_young_until_an_interval_old_or_an_interval_ahead() {
    assert_eq!(
        [
            is_young(Some(1000), 1500, 600),
            is_young(Some(1000), 1600, 600),
            is_young(Some(2000), 1000, 600),
            is_young(Some(1500), 1000, 600),
            is_young(None, 1000, 600),
        ],
        [true, false, false, true, false]
    );
}

#[test]
fn a_gated_row_is_pending_again_in_place_and_others_are_untouched() {
    let gated = json!({"repo":"a","ci":"success","gated":true,"x":1});
    let bare = json!({"repo":"a","gated":true});
    let plain = json!({"repo":"a","ci":"success","gated":false});

    assert_eq!(
        serde_json::to_string(&ungate(gated)).unwrap(),
        r#"{"repo":"a","ci":"pending","x":1}"#
    );
    assert_eq!(
        serde_json::to_string(&ungate(bare)).unwrap(),
        r#"{"repo":"a","ci":"pending"}"#
    );
    assert_eq!(ungate(plain.clone()), plain);
}

#[test]
fn a_row_keeps_its_first_sighting_and_a_new_one_gets_the_clock() {
    let rows = carry_seen_at(
        vec![json!({"url":"a"}), json!({"url":"b"})],
        &[
            json!({"url":"a","seenAt":"then"}),
            json!({"url":"b","seenAt":""}),
        ],
        "now",
    );

    assert_eq!(
        rows,
        vec![
            json!({"url":"a","seenAt":"then"}),
            json!({"url":"b","seenAt":"now"})
        ]
    );
}

#[test]
fn watched_keys_name_each_github_pull_request_once_in_lower_case() {
    let keys = watched_keys(&[
        "https://github.com/Acme/App/pull/7",
        "https://github.com/Acme/App/pull/7/files",
        "https://example.com/x",
    ])
    .unwrap();

    assert_eq!(keys, BTreeSet::from(["acme/app#7".to_owned()]));
}

#[test]
fn javascript_prints_floats_and_array_index_keys_differently() {
    assert_eq!(
        [
            plain(&json!({"a": [1, "x", null]})),
            plain(&json!({"a": 1.5})),
            plain(&json!({"7": 1})),
            plain(&json!({"a": 9_007_199_254_740_993_i64})),
        ],
        [true, false, false, false]
    );
}
