//! What the decorators add to a card, against `tests/golden/decor.json`.

#[cfg(test)]
mod cases {
    use std::collections::{BTreeMap, BTreeSet};

    use ob_proto::gui::Sidebar;
    use ob_sidebar::{Badge, Decor, DecorRecord, Entry, decor_error, decor_input, with_decor};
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

    fn row(value: &Value) -> Value {
        let mut row = json!({ "ws": "a", "agent": { "state": "empty" }, "repos": [], "iceboxed": false, "blocked": false, "review": false });

        row.as_object_mut()
            .expect("row")
            .extend(value.as_object().expect("fields").clone());
        row
    }

    #[test]
    fn decorators_see_the_workspace_cards_of_the_view_by_their_old_lane_names() {
        let view: Sidebar = parse(&json!({ "workspaces": [
            row(&json!({ "ws": "w10", "agent": { "state": "busy" }, "group": "waiting-for-input" })),
            row(&json!({ "ws": "w2", "title": "Fix it", "item": "#2", "agent": { "state": "busy" },
                "group": "burning-tokens",
                "repos": [{ "repo": "x10" }, { "repo": "x2", "branch": "", "pr": 4 }] })),
            row(&json!({ "ws": "review", "review": true })),
            row(&json!({ "ws": "iced", "iceboxed": true })),
            row(&json!({ "ws": "admin" })),
        ] }));
        let unseen = BTreeSet::from(["admin".to_owned()]);

        assert_eq!(
            json!(decor_input(
                &view,
                &unseen,
                &BTreeSet::from(["w10".to_owned()])
            )),
            json!([
                { "name": "w2", "item": "#2", "title": "#2: Fix it", "agent": "busy", "lane": "Burning Tokens",
                  "repos": [{ "repo": "x2", "pr": 4 }, { "repo": "x10" }] },
                { "name": "w10", "title": "w10", "agent": "waiting", "lane": "Waiting for input", "repos": [] },
            ])
        );
    }

    #[test]
    fn decorators_decorate_the_workspace_cards() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/decor.json")).expect("golden json");

        for case in golden["decor"].as_array().expect("decor") {
            let list: Vec<Entry> = parse(&case["list"]);
            let ids: Vec<String> = parse(&case["ids"]);
            let records: BTreeMap<String, DecorRecord> = parse(&case["records"]);
            let decorated: Vec<Value> =
                with_decor(&list, &ids, &records).iter().map(view).collect();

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
