//! What the decorators add to a card, against `tests/golden/decor.json`.

#[cfg(test)]
mod cases {
    use std::collections::BTreeMap;

    use ob_sidebar::{
        Badge, Claim, Decor, DecorRecord, Entry, decor_error, decor_input, with_decor,
    };
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    fn parse<T: serde::de::DeserializeOwned>(value: &Value) -> T {
        serde_json::from_value(value.clone()).expect("typed")
    }

    fn num(value: f64) -> Value {
        serde_json::from_str(&value.to_string()).expect("number")
    }

    fn badge_json(badge: &Badge) -> Value {
        badge.color.as_ref().map_or(
            json!({ "text": badge.text }),
            |color| json!({ "text": badge.text, "color": color }),
        )
    }

    fn decor_json(decor: &Decor) -> Value {
        let sort: serde_json::Map<String, Value> = decor
            .sort
            .iter()
            .map(|(id, value)| (id.clone(), num(*value)))
            .collect();
        let badges: Vec<Value> = decor.badges.iter().map(badge_json).collect();

        json!({ "badges": badges, "sort": sort, "group": decor.group })
    }

    fn view(entry: &Entry) -> Value {
        json!({ "tab": entry.tab, "decor": entry.decor.as_ref().map_or(Value::Null, decor_json) })
    }

    #[test]
    fn decorators_keep_the_old_lane_names_for_renamed_groups() {
        let list: Vec<Entry> = parse(&json!([
            { "tab": "a", "section": "workspaces", "state": "busy" },
            { "tab": "b", "section": "workspaces", "state": "waiting" },
        ]));
        let lanes: Vec<Option<String>> = decor_input(&list, &BTreeMap::new())
            .into_iter()
            .map(|row| row.lane)
            .collect();

        assert_eq!(
            lanes,
            [
                Some("Burning Tokens".to_owned()),
                Some("Waiting for input".to_owned())
            ]
        );
    }

    #[test]
    fn decorators_see_and_decorate_the_workspace_cards() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/decor.json")).expect("golden json");

        for case in golden["decor"].as_array().expect("decor") {
            let list: Vec<Entry> = parse(&case["list"]);
            let claims: BTreeMap<String, Vec<Claim>> = parse(&case["claims"]);
            let ids: Vec<String> = parse(&case["ids"]);
            let records: BTreeMap<String, DecorRecord> = parse(&case["records"]);
            let input = json!({ "workspaces": decor_input(&list, &claims) });
            let decorated: Vec<Value> =
                with_decor(&list, &ids, &records).iter().map(view).collect();

            assert_eq!(input, case["input"], "input of {case}");
            assert_eq!(
                Value::Array(decorated),
                case["decorated"],
                "decorated of {case}"
            );
            assert_eq!(
                decor_error(&ids, &records).map_or(Value::Null, Value::String),
                case["error"],
                "error of {case}"
            );
        }
    }
}
