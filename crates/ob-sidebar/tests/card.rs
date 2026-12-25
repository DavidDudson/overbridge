//! The card rows, against `tests/golden/card.json`.

#[cfg(test)]
mod cases {
    use ob_sidebar::{
        CardView, Checks, Entry, Section, entry_height, entry_lines, header_at, header_for,
        starts_lane,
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

    fn headed(tab: &str, headline: &str) -> Entry {
        serde_json::from_value(serde_json::json!({
            "tab": tab, "section": "workspaces", "glyph": "g", "label": tab, "state": "busy",
            "card": { "headline": { "key": headline, "class": "running", "glyph": "g", "color": "grey", "text": headline }, "chips": [], "pending": [] }
        }))
        .expect("entry")
    }

    #[test]
    fn the_header_takes_the_colour_of_its_group_and_the_title_none() {
        let view = view_of(&serde_json::json!({ "now": 0 }));
        // (headline, the SGR codes that open the header's name): bold red, bold yellow, blue, dim
        let table = [
            ("failure.ci", "\x1b[1m\x1b[31m"),
            ("failure.conflict", "\x1b[1m\x1b[31m"),
            ("failure.changes", "\x1b[1m\x1b[33m"),
            ("pending.question", "\x1b[1m\x1b[33m"),
            ("run.working", "\x1b[34m"),
            ("wait.reviewer", "\x1b[2m"),
            ("rest.merged", "\x1b[2m"),
        ];

        for (headline, opening) in table {
            let entry = headed("a", headline);
            let header = header_for(&entry, 30);
            let lines = entry_lines(&entry, 1, false, 30, &view);

            assert!(header.contains(opening), "{headline}: {header:?}");
            assert!(!lines[0].contains('\x1b'), "{headline}: {:?}", lines[0]);
        }
    }

    #[test]
    fn a_header_cut_by_a_narrow_pane_keeps_its_colour() {
        let header = header_for(&headed("a", "failure.ci"), 8);

        assert!(header.contains("\x1b[1m\x1b[31m"), "{header:?}");
    }

    #[test]
    fn a_tab_badge_that_colours_each_icon_paints_them_apart() {
        let view = view_of(&serde_json::json!({ "now": 0 }));
        let mut entry = headed("a", "wait.check");
        entry.badge = serde_json::from_value(serde_json::json!({
            "count": 2, "each_color": true,
            "icons": [
                { "icon": "r", "color": "yellow", "rank": 0 },
                { "icon": "r", "color": "purple", "rank": 0 }
            ]
        }))
        .ok();

        let lines = entry_lines(&entry, 1, false, 40, &view).join("\n");

        assert!(lines.contains("r\x1b[0m\x1b[35mr\x1b[0m"), "{lines:?}");
    }

    #[test]
    fn a_heavy_check_icon_is_purple() {
        let view = view_of(&serde_json::json!({ "now": 0 }));
        let mut entry = headed("a", "wait.check");
        entry.checks = Some(Checks {
            running: 2,
            waiting: 0,
            heavy_running: 1,
            heavy_waiting: 0,
        });

        let status = &entry_lines(&entry, 1, false, 40, &view)[1];

        assert!(
            status.contains("\x1b[33m\u{f04e6}\x1b[0m \x1b[35m\u{f04e6}"),
            "{status:?}"
        );
    }

    #[test]
    fn the_status_row_shows_one_icon_per_check() {
        let view = view_of(&serde_json::json!({ "now": 0 }));
        let mut entry = headed("a", "wait.check");
        entry.checks = Some(Checks {
            running: 1,
            waiting: 2,
            heavy_running: 0,
            heavy_waiting: 0,
        });

        let lines = entry_lines(&entry, 1, true, 40, &view);

        assert!(
            lines[1].contains("\u{f04e6} \u{f051f} \u{f051f}"),
            "{:?}",
            lines[1]
        );
    }

    #[test]
    fn a_group_header_carries_its_count() {
        let list = vec![
            headed("a", "run.working"),
            headed("b", "run.working"),
            headed("c", "rest.idle"),
        ];
        let plain = |text: String| {
            let mut out = String::new();
            let mut rest = text.as_str();

            while let Some((before, after)) = rest.split_once('\u{1b}') {
                out.push_str(before);
                rest = after.split_once('m').map_or("", |(_, tail)| tail);
            }

            out.push_str(rest);

            out
        };

        assert_eq!(
            plain(header_at(&list, 0, 30)),
            "── \u{f0493} Burning Tokens (2) ──────"
        );
        assert_eq!(
            plain(header_at(&list, 2, 30)),
            "── ■ Idle (1) ────────────────"
        );

        let mut folded = list;

        folded.remove(1);
        folded[0].folded = 1;

        assert_eq!(
            plain(header_at(&folded, 0, 30)),
            "── \u{f0493} Burning Tokens (2) ▸ ────"
        );
    }
}
