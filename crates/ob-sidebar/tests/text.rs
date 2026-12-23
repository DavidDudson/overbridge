//! The card text against what the TypeScript printed (`tests/golden/text.json`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{
        Badge, Entry, StatusLine, badged_row, bar_text, duration_text, status_for, wrap_text,
    };
    use ob_termtext::Color;
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/text.json")).expect("golden json")
    }

    fn name(color: Color) -> &'static str {
        [
            ("red", Color::Red),
            ("green", Color::Green),
            ("yellow", Color::Yellow),
            ("blue", Color::Blue),
            ("purple", Color::Purple),
            ("cyan", Color::Cyan),
            ("grey", Color::Grey),
        ]
        .into_iter()
        .find(|(_, candidate)| *candidate == color)
        .map(|(label, _)| label)
        .expect("a palette colour")
    }

    fn line_json(line: &StatusLine) -> Value {
        let mut out = serde_json::Map::new();

        out.insert("text".to_owned(), json!(line.text));
        out.insert("color".to_owned(), json!(name(line.color)));

        if let Some(time) = &line.time {
            out.insert("time".to_owned(), json!(time));
        }

        if let Some(tint) = &line.tint {
            out.insert(
                "tint".to_owned(),
                json!({ "text": tint.text, "color": name(tint.color) }),
            );
        }

        if let Some(bar) = &line.bar {
            assert!(
                !bar_text(bar).is_empty() || bar.is_empty(),
                "bar glyphs join"
            );
            let cells: Vec<Value> = bar
                .iter()
                .map(|cell| json!({ "glyph": cell.glyph, "color": cell.color }))
                .collect();
            out.insert("bar".to_owned(), Value::Array(cells));
        }

        Value::Object(out)
    }

    #[test]
    fn status_lines_match() {
        let golden = golden();
        let cases = golden["status"].as_array().expect("cases");
        assert!(cases.len() > 1000, "the golden covers the grid");

        for case in cases {
            let entry: Entry = serde_json::from_value(case["entry"].clone()).expect("entry");
            let now = case["now"].as_f64().expect("now");
            let got = status_for(&entry, now).map_or(Value::Null, |line| line_json(&line));

            assert_eq!(got, case["out"], "status of {}", case["entry"]);
        }
    }

    #[test]
    fn task_counts_follow_the_status() {
        for (fields, want) in [
            (
                json!({ "state": "idle", "task": "review", "tasks": "2 left" }),
                Some(" · 2 left - review"),
            ),
            (json!({ "tasks": "AC 1/2" }), Some("no session · AC 1/2")),
            (json!({}), None),
        ] {
            let mut entry = fields;
            entry["tab"] = json!("ws");
            entry["section"] = json!("workspaces");
            let entry: Entry = serde_json::from_value(entry).expect("entry");
            let got = status_for(&entry, 0.0).map(|line| line.text);

            assert_eq!(got.is_some(), want.is_some(), "{want:?}");
            assert!(
                got.iter().zip(want).all(|(got, want)| got.ends_with(want)),
                "{got:?} ends with {want:?}"
            );
        }
    }

    #[test]
    fn durations_match() {
        for case in golden()["durations"].as_array().expect("cases") {
            let millis = case["ms"].as_f64().expect("ms");
            let seconds = case["seconds"].as_bool().expect("seconds");

            assert_eq!(
                duration_text(millis, seconds),
                case["out"].as_str().expect("text"),
                "{case}"
            );
        }
    }

    #[test]
    fn wrapping_matches() {
        for case in golden()["wraps"].as_array().expect("cases") {
            let width = usize::try_from(case["width"].as_u64().expect("width")).expect("fits");

            assert_eq!(
                json!(wrap_text(case["text"].as_str().expect("text"), width)),
                case["out"],
                "{case}"
            );
        }
    }

    #[test]
    fn badged_rows_match() {
        for case in golden()["badged"].as_array().expect("cases") {
            let badges: Vec<Badge> =
                serde_json::from_value(case["badges"].clone()).expect("badges");
            let inner = usize::try_from(case["inner"].as_u64().expect("inner")).expect("fits");
            let row = badged_row(
                case["text"].as_str().expect("text"),
                &badges,
                case["edge"].as_str(),
                inner,
            );
            let got = json!({
                "status": row.status,
                "badges": row.badges.iter().map(|badge| badge.color.as_ref().map_or_else(
                    || json!({ "text": badge.text }),
                    |color| json!({ "text": badge.text, "color": color }),
                )).collect::<Vec<_>>(),
                "pad": row.pad,
                "edge": row.edge,
            });

            assert_eq!(got, case["out"], "{case}");
        }
    }
}
