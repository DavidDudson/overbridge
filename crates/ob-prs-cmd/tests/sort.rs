//! The reviews sort against what `sortPrRows` ordered for 40 generated lists in each mode.

use ob_prs_cmd::{PrRow, SortMode, natural_cmp, sort_pr_rows};
use pretty_assertions::assert_eq;
use serde_json::Value;
use std::cmp::Ordering;

#[test]
fn orders_each_list_as_the_typescript_does() {
    let golden: Value =
        serde_json::from_str(include_str!("golden/sort.json")).expect("golden parses");

    for (at, set) in golden["sets"].as_array().expect("sets").iter().enumerate() {
        let rows: Vec<PrRow> = serde_json::from_value(set["rows"].clone()).expect("rows parse");

        for (mode, name) in [
            (SortMode::Alpha, "alpha"),
            (SortMode::Status, "status"),
            (SortMode::Age, "age"),
        ] {
            let urls: Vec<String> = sort_pr_rows(&rows, mode)
                .into_iter()
                .map(|row| row.url)
                .collect();

            assert_eq!(
                serde_json::json!(urls),
                set["order"][name],
                "list {at}, {name}"
            );
        }
    }
}

#[test]
fn numbers_go_by_value_and_lower_case_wins_a_tie() {
    assert_eq!(natural_cmp("o/r#9", "o/r#10"), Ordering::Less);
    assert_eq!(natural_cmp("o/r#09", "o/r#9"), Ordering::Equal);
    assert_eq!(natural_cmp("o/r#1", "O/R#1"), Ordering::Less);
}
