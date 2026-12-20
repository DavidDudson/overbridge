//! The card rows against what the TypeScript printed (`tests/golden/card.json`, made by `tests/golden/record-card.ts` from `src/sidebar.ts`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{
        CardView, Entry, Section, entry_height, entry_lines, header_for, starts_lane,
    };
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/card.json")).expect("golden json")
    }

    fn view_of(value: &Value) -> CardView {
        serde_json::from_value(value.clone()).expect("view")
    }

    fn header_of(entry: &Entry) -> Value {
        if entry.section == Section::Orchestration {
            Value::Null
        } else {
            Value::String(header_for(entry, 30))
        }
    }

    #[test]
    fn card_rows_match() {
        let golden = golden();
        let cases = golden["cases"].as_array().expect("cases");
        assert!(cases.len() >= 1000, "the golden covers the grid");

        for case in cases {
            let entry: Entry = serde_json::from_value(case["entry"].clone()).expect("entry");
            let index = case["index"].as_i64().expect("index");
            let selected = case["selected"].as_bool().expect("selected");
            let inner = usize::try_from(case["inner"].as_u64().expect("inner")).expect("inner");
            let now = case["now"].as_f64().expect("now");
            let mut view = view_of(&case["view"]);
            view.now = now;
            let lines = entry_lines(&entry, index, selected, inner, &view);
            let height = entry_height(&entry, index, inner, &view);

            assert_eq!(
                serde_json::to_value(&lines).expect("lines"),
                case["lines"],
                "rows of {} at {inner}",
                case["entry"]
            );
            assert_eq!(
                u64::try_from(height).expect("height"),
                case["height"].as_u64().expect("height"),
                "height of {}",
                case["entry"]
            );
        }
    }

    #[test]
    fn lane_headers_match() {
        let golden = golden();

        for case in golden["lists"].as_array().expect("lists") {
            let list: Vec<Entry> = serde_json::from_value(case["list"].clone()).expect("list");

            for (position, entry) in list.iter().enumerate() {
                assert_eq!(
                    starts_lane(&list, position),
                    case["starts"][position].as_bool().expect("starts"),
                    "starts at {position} of {}",
                    case["list"]
                );
                assert_eq!(
                    header_of(entry),
                    case["headers"][position],
                    "header of {}",
                    case["list"]
                );
            }
        }
    }
}
