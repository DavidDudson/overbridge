//! The list rules against what the TypeScript printed (`tests/golden/core.json`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{
        Entry, Lane, SidebarSort, arrange_entries, body_rows_for, clamp_scroll, lane_of,
        pinned_rows_for, scroll_for, sort_entries, wants_you,
    };
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/core.json")).expect("golden json")
    }

    fn entries(value: &Value) -> Vec<Entry> {
        serde_json::from_value(value.clone()).expect("entries")
    }

    fn entry(value: &Value) -> Entry {
        serde_json::from_value(value.clone()).expect("entry")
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

    #[test]
    fn lanes_and_wants_you_match() {
        let golden = golden();
        let cases = golden["lanes"].as_array().expect("cases");
        assert!(
            cases.len() > 100,
            "the golden covers what is left of the grid"
        );

        for case in cases {
            let item = entry(&case["entry"]);
            let lane = lane_of(&item).map(Lane::label);

            assert_eq!(lane, case["lane"].as_str(), "lane of {:?}", case["entry"]);
            assert_eq!(
                wants_you(&item),
                case["wants"].as_bool().expect("flag"),
                "wants {:?}",
                case["entry"]
            );
        }
    }

    /// A workspace entry with the card the server would send: its headline key, pending items (kind, since) and agent start.
    fn ws(tab: &str, headline: &str, pending: &[(&str, u64)], since: Option<u64>) -> Value {
        let items: Vec<Value> = pending
            .iter()
            .map(|(kind, at)| json!({ "kind": kind, "count": 1, "since": at }))
            .collect();
        let mut value = json!({
            "tab": tab, "section": "workspaces", "glyph": "g", "label": tab, "state": "busy",
            "card": {
                "headline": { "key": headline, "class": "running", "glyph": "g", "color": "grey", "text": headline },
                "chips": [], "pending": items
            }
        });

        if let Some(at) = since {
            value["since"] = json!(at);
        }

        value
    }

    fn mixed() -> Vec<Entry> {
        let mut review = ws("rev-env", "rest.idle", &[], None);
        review["section"] = json!("reviews");
        let mut local = ws("local-rev", "rest.idle", &[], Some(10));
        local["section"] = json!("local review");
        local["state"] = json!("idle");
        let mut orchestrator = ws("@root", "rest.idle", &[], None);
        orchestrator["section"] = json!("orchestration");
        let mut stalled = ws("stalled", "rest.idle", &[], Some(20));
        stalled["finish"] = json!("stalled");
        let mut broken = ws("broken", "rest.idle", &[], Some(30));
        broken["fault"] = json!("bad cache");
        let mut bare = ws("bare-busy", "run.working", &[], Some(5));
        bare["card"] = Value::Null;

        entries(&json!([
            ws("idle-b", "rest.idle", &[], Some(5)),
            ws("work-b", "run.working", &[], Some(200)),
            review,
            ws("ci-red", "failure.ci", &[], Some(50)),
            ws("plan", "pending.plan", &[("plan-approval", 300)], None),
            ws("ask-new", "pending.question", &[("question", 900)], None),
            ws("ask-old", "pending.question", &[("question", 100)], None),
            ws("merged", "rest.merged", &[], Some(7)),
            ws(
                "props-working",
                "run.working",
                &[("comment-approval", 800)],
                Some(1)
            ),
            ws("work-a", "run.working", &[], Some(200)),
            ws("queued", "wait.ci", &[], Some(9)),
            orchestrator,
            local,
            stalled,
            broken,
            bare,
            ws("idle-a", "rest.idle", &[], Some(5)),
        ]))
    }

    #[test]
    fn the_list_orders_by_group_then_wait_then_name() {
        let sorted = tabs(&sort_entries(&mixed(), &SidebarSort::Status, None));

        assert_eq!(
            sorted,
            [
                "@root",
                "props-working",
                "ask-old",
                "ask-new",
                "plan",
                "stalled",
                "broken",
                "local-rev",
                "ci-red",
                "bare-busy",
                "work-a",
                "work-b",
                "queued",
                "idle-a",
                "idle-b",
                "merged",
                "rev-env",
            ]
        );
    }

    #[test]
    fn comment_proposals_outrank_a_working_agent() {
        let list = mixed();
        let item = list
            .iter()
            .find(|item| item.tab == "props-working")
            .expect("entry");

        assert_eq!(lane_of(item).map(Lane::label), Some("Comment proposals"));
        assert!(wants_you(item));
    }

    #[test]
    fn only_what_needs_you_and_rests_stays_in_the_focused_view() {
        let arranged = arrange_entries(&mixed(), &SidebarSort::Status, true, Some("work-b"), None);

        assert_eq!(
            tabs(&arranged.list),
            [
                "@root",
                "props-working",
                "ask-old",
                "ask-new",
                "plan",
                "stalled",
                "broken",
                "local-rev",
                "ci-red",
                "work-b",
                "idle-a",
                "idle-b",
                "merged",
                "rev-env"
            ]
        );
        assert_eq!(arranged.hidden, 3);
    }

    #[test]
    fn the_order_holds_when_the_list_arrives_in_another_order() {
        let mut list = mixed();
        let want = tabs(&sort_entries(&list, &SidebarSort::Status, None));

        list.reverse();

        assert_eq!(tabs(&sort_entries(&list, &SidebarSort::Status, None)), want);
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
