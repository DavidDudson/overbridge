//! The icebox hint and the review line against the TypeScript (`tests/golden/hints.json`, frozen: the TypeScript that recorded it is gone).

#[cfg(test)]
mod cases {
    use ob_sidebar::{
        HeldCounts, IdleFacts, ReviewRecord, icebox_hint, idle_days_for, parse_held, review_line,
    };
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/hints.json")).expect("golden json")
    }

    #[test]
    fn idle_days_match() {
        let golden = golden();

        for case in golden["idle"].as_array().expect("idle") {
            let facts = &case["facts"];
            let found = IdleFacts {
                idle_days: facts["idleDays"].as_f64(),
                draft_only: facts["draftOnly"].as_bool(),
                activity_ms: facts["activityMs"]
                    .as_array()
                    .expect("activity")
                    .iter()
                    .map(Value::as_f64)
                    .collect(),
                now: facts["now"].as_f64().expect("now"),
            };

            assert_eq!(
                idle_days_for(&found),
                case["days"].as_f64(),
                "idle days of {case}"
            );
            assert_eq!(
                icebox_hint(&found),
                case["days"]
                    .as_f64()
                    .map(|days| format!("draft PRs idle {days}d · icebox?")),
                "hint of {case}"
            );
        }
    }

    #[test]
    fn review_lines_match() {
        let golden = golden();

        for case in golden["lines"].as_array().expect("lines") {
            let held = parse_held(case["text"].as_str().expect("text"));
            let counts = held.map(|found| {
                (
                    u64::try_from(found.kept).expect("kept"),
                    u64::try_from(found.total).expect("total"),
                )
            });
            let expected = case["counts"].as_object().map(|map| {
                (
                    map["kept"].as_u64().expect("kept"),
                    map["total"].as_u64().expect("total"),
                )
            });
            let review = ReviewRecord {
                slug: "o/r".to_owned(),
                pr: 12,
                status: case["status"].as_str().expect("status").to_owned(),
            };

            assert_eq!(counts, expected, "held of {case}");
            assert_eq!(
                review_line(&review, held),
                case["line"].as_str().expect("line"),
                "line of {case}"
            );
        }
    }

    #[test]
    fn a_held_count_prints_kept_over_total() {
        let review = ReviewRecord {
            slug: "a/b".to_owned(),
            pr: 3,
            status: "ready".to_owned(),
        };

        assert_eq!(
            review_line(&review, Some(HeldCounts { kept: 2, total: 5 })),
            "review a/b#3 · 2/5 held"
        );
    }
}
