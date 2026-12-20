//! The frame, help panel, footer and finished rows against what the TypeScript printed (`tests/golden/frame.json`, made by `tests/golden/record-frame.ts` under a zone five hours east of UTC).

#[cfg(test)]
mod cases {
    use ob_sidebar::{
        CardView, Entry, Finished, Footer, Frame, HelpGroup, Hours, Limits, SidebarSort,
        border_label, finished_rows, footer_rows, help_lines, panel_rows, render_help,
        render_sidebar, scroll_help, workspaces_title,
    };
    use pretty_assertions::assert_eq;
    use serde::de::DeserializeOwned;
    use serde_json::Value;

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/frame.json")).expect("golden json")
    }

    fn parse<T: DeserializeOwned>(value: &Value) -> T {
        serde_json::from_value(value.clone()).expect("typed")
    }

    fn count(value: &Value) -> usize {
        usize::try_from(value.as_u64().expect("count")).expect("count")
    }

    fn strings(rows: &[String]) -> Value {
        serde_json::to_value(rows).expect("rows")
    }

    #[test]
    fn sidebar_frames_match() {
        let golden = golden();
        let offset_min = golden["offsetMin"].as_f64().expect("offset");
        let frames = golden["frames"].as_array().expect("frames");
        assert!(frames.len() >= 150, "the golden covers the grid");

        for case in frames {
            let list: Vec<Entry> = parse(&case["list"]);
            let limits: Option<Limits> = parse(&case["limits"]);
            let footer: Footer = parse(&case["footer"]);
            let mut view: CardView = parse(&case["view"]);
            view.now = 1_800_000_000_000.0;
            let sort = case["sort"].as_str().and_then(SidebarSort::parse);
            let help: Vec<String> = parse(&case["help"]);
            let finished: Vec<Finished> = parse(&case["finished"]);
            let working = Some(&case["hours"]).filter(|hours| !hours.is_null());
            let frame = Frame {
                offset: count(&case["offset"]),
                height: count(&case["height"]),
                width: count(&case["width"]),
                limits: limits.as_ref(),
                now: view.now,
                version: case["version"].as_str().expect("version"),
                footer: &footer,
                view: &view,
                sort: sort.as_ref(),
                grouping: case["grouping"].as_str(),
                hidden: case["hidden"]
                    .as_u64()
                    .map(|hidden| usize::try_from(hidden).expect("hidden")),
                help: &help,
                hours: Hours {
                    working,
                    offset_min,
                },
                finished: &finished,
            };
            let rows = render_sidebar(&list, case["current"].as_i64().expect("current"), &frame);

            assert_eq!(strings(&rows), case["rows"], "frame of {case}");
        }
    }

    #[test]
    fn help_panels_match() {
        let golden = golden();

        for case in golden["helps"].as_array().expect("helps") {
            let inner = count(&case["inner"]);
            let height = count(&case["height"]);
            let lines: Vec<String> = parse(&case["lines"]);
            let offset = count(&case["offset"]);
            let rows = panel_rows(case["open"].as_bool().expect("open"), height, lines.len());

            assert_eq!(count(&case["rows"]), rows, "rows of {case}");
            assert_eq!(
                count(&case["scrolled"]),
                scroll_help(offset, 1, lines.len(), rows),
                "scroll of {case}"
            );
            assert_eq!(
                strings(&render_help(&lines, offset, rows, inner + 4)),
                case["rendered"],
                "panel of {case}"
            );
        }

        let groups: Vec<HelpGroup> = serde_json::from_value(serde_json::json!([
            { "title": "Navigate", "entries": [{ "key": "j/k", "word": "next / previous tab" }, { "key": "h/l", "word": "tab history back / forward" }, { "key": "1-9", "word": "go to workspace" }, { "key": "click", "word": "go to tab" }] },
            { "title": "Empty", "entries": [] },
            { "title": "Other", "entries": [{ "key": "?", "word": "this help" }, { "key": "q", "word": "quit sidebar" }] },
        ]))
        .expect("groups");

        for case in golden["helps"].as_array().expect("helps") {
            let wanted: Vec<String> = parse(&case["lines"]);

            assert_eq!(
                help_lines(&groups, count(&case["inner"])),
                wanted,
                "lines of {case}"
            );
        }
    }

    #[test]
    fn titles_labels_footers_and_finished_match() {
        let golden = golden();

        for case in golden["titles"].as_array().expect("titles") {
            let list: Vec<Entry> = parse(&case["list"]);
            let sort = case["sort"].as_str().and_then(SidebarSort::parse);
            let hidden = case["hidden"]
                .as_u64()
                .map(|hidden| usize::try_from(hidden).expect("hidden"));
            let title = workspaces_title(&list, sort.as_ref(), hidden, case["grouping"].as_str());

            assert_eq!(Value::String(title), case["out"], "title of {case}");
        }

        for case in golden["labels"].as_array().expect("labels") {
            let label = border_label(case["version"].as_str().expect("version"));

            assert_eq!(Value::String(label), case["out"]);
        }

        for case in golden["footers"].as_array().expect("footers") {
            let footer: Footer = parse(&case["footer"]);

            assert_eq!(
                strings(&footer_rows(&footer, count(&case["inner"]))),
                case["rows"],
                "footer of {case}"
            );
        }

        for case in golden["finishedCases"].as_array().expect("finished") {
            let records: Vec<Finished> = parse(&case["records"]);
            let rows = finished_rows(
                &records,
                count(&case["inner"]),
                1_800_000_000_000.0,
                count(&case["spare"]),
            );

            assert_eq!(strings(&rows), case["rows"], "finished of {case}");
        }
    }
}
