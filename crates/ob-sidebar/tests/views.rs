//! Cycling the views against what the TypeScript printed (`tests/golden/views.json`, made by `tests/golden/record-views.ts`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{
        Entry, Grouping, Layout, SidebarSort, group_order, next_grouping, next_sort,
        offered_grouping, offered_sort, sort_entries,
    };
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/views.json")).expect("golden json")
    }

    fn texts(value: &Value) -> Vec<String> {
        value
            .as_array()
            .expect("list")
            .iter()
            .map(|item| item.as_str().expect("text").to_owned())
            .collect()
    }

    fn mode(value: &Value) -> SidebarSort {
        SidebarSort::parse(value.as_str().expect("mode")).expect("known mode")
    }

    fn label(sort: &SidebarSort) -> String {
        match sort {
            SidebarSort::Alpha => "alpha".to_owned(),
            SidebarSort::Status => "status".to_owned(),
            SidebarSort::Age => "age".to_owned(),
            SidebarSort::Decor(id) => format!("decor:{id}"),
        }
    }

    #[test]
    fn the_sort_and_group_cycles_match() {
        let golden = golden();

        for case in golden["nextSorts"].as_array().expect("cases") {
            assert_eq!(
                label(&next_sort(&mode(&case["mode"]), &texts(&case["ids"]))),
                case["out"].as_str().expect("out"),
                "{case}"
            );
        }

        for case in golden["offeredSorts"].as_array().expect("cases") {
            assert_eq!(
                label(&offered_sort(
                    &mode(&case["mode"]),
                    &texts(&case["configured"])
                )),
                case["out"].as_str().expect("out"),
                "{case}"
            );
        }

        for case in golden["nextGroupings"].as_array().expect("cases") {
            assert_eq!(
                next_grouping(case["current"].as_str(), &texts(&case["ids"])).as_deref(),
                case["out"].as_str(),
                "{case}"
            );
        }

        for case in golden["offeredGroupings"].as_array().expect("cases") {
            assert_eq!(
                offered_grouping(case["current"].as_str(), &texts(&case["configured"])).as_deref(),
                case["out"].as_str(),
                "{case}"
            );
        }
    }

    #[test]
    fn the_layout_flips_by_width() {
        let golden = golden();
        let cases = golden["layouts"].as_array().expect("cases");

        assert_eq!(cases.len(), 15);

        for case in cases {
            let setting =
                Layout::parse(case["setting"].as_str().expect("setting")).expect("known layout");
            let width = usize::try_from(case["width"].as_u64().expect("width")).expect("fits");
            let flipped = if case["toggled"] == "wide" {
                Layout::Wide
            } else {
                Layout::Compact
            };

            assert_eq!(
                setting.is_compact(width),
                case["compact"].as_bool().expect("flag"),
                "{case}"
            );
            assert_eq!(setting.toggled(width), flipped, "{case}");
        }
    }

    #[test]
    fn group_headings_match() {
        for case in golden()["orders"].as_array().expect("cases") {
            assert_eq!(
                group_order(&texts(&case["listed"]), &texts(&case["named"])),
                texts(&case["out"]),
                "{case}"
            );
        }
    }

    #[test]
    fn grouped_lists_match() {
        let golden = golden();
        let list: Vec<Entry> = serde_json::from_value(golden["list"].clone()).expect("entries");

        for case in golden["grouped"].as_array().expect("cases") {
            let grouping = Grouping {
                id: case["grouping"]["id"].as_str().expect("id").to_owned(),
                listed: texts(&case["grouping"]["listed"]),
            };
            let sorted = sort_entries(&list, &mode(&case["mode"]), Some(&grouping));
            let got: Vec<(String, Option<String>)> = sorted
                .iter()
                .map(|entry| (entry.tab.clone(), entry.group.clone()))
                .collect();
            let want: Vec<(String, Option<String>)> = case["out"]
                .as_array()
                .expect("out")
                .iter()
                .map(|row| {
                    (
                        row["tab"].as_str().expect("tab").to_owned(),
                        row["group"].as_str().map(str::to_owned),
                    )
                })
                .collect();

            assert_eq!(got, want, "{case}");
        }
    }
}
