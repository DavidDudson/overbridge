//! Which workspaces get a card and in what order, against the TypeScript (`tests/golden/order.json`, made by `tests/golden/record-order.ts`).

#[cfg(test)]
mod cases {
    use std::collections::HashSet;

    use ob_sidebar::{Record, Section, workspace_order};
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    fn name(section: Section) -> &'static str {
        match section {
            Section::Reviews => "reviews",
            Section::LocalReview => "local review",
            Section::Watching => "watching",
            Section::Workspaces => "workspaces",
            Section::Orchestration => "orchestration",
        }
    }

    fn record(ws: &str) -> Record {
        Record {
            ws: ws.to_owned(),
            hidden: false,
            review: false,
            local_review: false,
        }
    }

    #[test]
    fn the_order_matches() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/order.json")).expect("golden json");

        for case in golden["cases"].as_array().expect("cases") {
            let order: Vec<String> = serde_json::from_value(case["order"].clone()).expect("order");
            let records: Vec<Record> = case["records"]
                .as_array()
                .expect("records")
                .iter()
                .map(|found| Record {
                    hidden: found["hidden"] == true,
                    review: found["review"] == true,
                    ..record(found["ws"].as_str().expect("ws"))
                })
                .collect();
            let out: Vec<Value> = workspace_order(&order, &records, &HashSet::new())
                .iter()
                .map(|(ws, section)| json!({ "ws": ws, "section": name(*section) }))
                .collect();

            assert_eq!(Value::Array(out), case["out"], "order of {case}");
        }
    }

    #[test]
    fn local_reviews_and_watched_workspaces_sit_between_and_after() {
        let records = [
            Record {
                local_review: true,
                ..record("a")
            },
            record("b"),
            Record {
                review: true,
                ..record("c")
            },
            record("d"),
        ];
        let watched: HashSet<String> = ["d".to_owned()].into();
        let out = workspace_order(&[], &records, &watched);

        assert_eq!(
            out,
            [
                ("b".to_owned(), Section::Workspaces),
                ("a".to_owned(), Section::LocalReview),
                ("c".to_owned(), Section::Reviews),
                ("d".to_owned(), Section::Watching)
            ]
        );
    }
}
