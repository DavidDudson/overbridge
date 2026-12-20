//! The list rules against what the TypeScript printed (`tests/golden/core.json`, made by `tests/golden/record-core.ts` from `src/sidebar.ts`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{
        Entry, SidebarSort, arrange_entries, body_rows_for, clamp_scroll, lane_of, pinned_rows_for,
        scroll_for, sort_entries, wants_you,
    };
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/core.json")).expect("golden json")
    }

    fn entries(value: &Value) -> Vec<Entry> {
        serde_json::from_value(value.clone()).expect("entries")
    }

    fn entry(value: &Value) -> Entry {
        serde_json::from_value(value.clone()).expect("entry")
    }

    fn mode(value: &Value) -> SidebarSort {
        SidebarSort::parse(value.as_str().expect("mode")).expect("known mode")
    }

    fn number(value: &Value) -> usize {
        usize::try_from(value.as_u64().expect("number")).expect("fits")
    }

    fn numbers(value: &Value) -> Vec<usize> {
        value.as_array().expect("list").iter().map(number).collect()
    }

    fn tabs(list: &[Entry]) -> Vec<String> {
        list.iter().map(|item| item.tab.clone()).collect()
    }

    fn names(value: &Value) -> Vec<String> {
        value
            .as_array()
            .expect("list")
            .iter()
            .map(|item| item.as_str().expect("name").to_owned())
            .collect()
    }

    #[test]
    fn lanes_and_wants_you_match() {
        let golden = golden();
        let cases = golden["lanes"].as_array().expect("cases");
        assert!(cases.len() > 500, "the golden covers the grid");

        for case in cases {
            let item = entry(&case["entry"]);
            let lane = lane_of(&item).map(ob_sidebar::Lane::label);

            assert_eq!(lane, case["lane"].as_str(), "lane of {:?}", case["entry"]);
            assert_eq!(
                wants_you(&item),
                case["wants"].as_bool().expect("flag"),
                "wants {:?}",
                case["entry"]
            );
        }
    }

    #[test]
    fn sort_order_matches() {
        let golden = golden();
        let list = entries(&golden["list"]);

        for case in golden["sorts"].as_array().expect("cases") {
            assert_eq!(
                tabs(&sort_entries(&list, &mode(&case["mode"]), None)),
                names(&case["order"]),
                "mode {}",
                case["mode"]
            );
        }
    }

    #[test]
    fn focus_and_hidden_count_match() {
        let golden = golden();
        let list = entries(&golden["list"]);

        for case in golden["arranged"].as_array().expect("cases") {
            let arranged = arrange_entries(
                &list,
                &mode(&case["mode"]),
                case["focused"].as_bool().expect("flag"),
                case["keep"].as_str(),
                None,
            );

            assert_eq!(tabs(&arranged.list), names(&case["order"]), "case {case}");
            assert_eq!(arranged.hidden, number(&case["hidden"]), "hidden {case}");
        }
    }

    #[test]
    fn scroll_and_row_maths_match() {
        let golden = golden();

        for case in golden["scroll"].as_array().expect("cases") {
            let heights = numbers(&case["heights"]);
            let rows = number(&case["rows"]);
            let offset = number(&case["offset"]);
            let got = if case["kind"] == "clamp" {
                clamp_scroll(offset, &heights, rows)
            } else {
                scroll_for(number(&case["selected"]), offset, &heights, rows)
            };

            assert_eq!(got, number(&case["out"]), "case {case}");
        }

        for case in golden["rowsFor"].as_array().expect("cases") {
            let got = body_rows_for(
                number(&case["height"]),
                number(&case["pinned"]),
                number(&case["footer"]),
                number(&case["help"]),
            );

            assert_eq!(got, number(&case["out"]), "case {case}");
        }

        for case in golden["pinnedRows"].as_array().expect("cases") {
            assert_eq!(
                pinned_rows_for(&numbers(&case["heights"]), number(&case["pinned"])),
                number(&case["out"]),
                "case {case}"
            );
        }
    }
}
