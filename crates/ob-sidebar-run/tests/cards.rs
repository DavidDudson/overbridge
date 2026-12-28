//! The server's state cards: read from a `sidebar` view body and kept by the feed.

#[cfg(test)]
mod cases {
    use ob_sidebar_run::{CardFeed, Change, cards_from, view_reader};
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    fn card(text: &str) -> Value {
        json!({ "headline": { "key": "k", "class": "rest", "glyph": "g", "color": "grey", "text": text }, "chips": [], "pending": [] })
    }

    fn program(script: &str) -> Vec<String> {
        vec![
            "sh".to_owned(),
            "-c".to_owned(),
            script.to_owned(),
            "ob".to_owned(),
        ]
    }

    #[test]
    fn rows_with_a_good_card_keep_it_and_an_unreadable_bar_is_dropped() {
        let mut barred = card("b");

        barred["progress"] = json!({ "bar": "nope" });

        let body = json!({ "workspaces": [{ "ws": "a", "state": card("a") }, { "ws": "b", "state": barred }, { "ws": "c" }, { "ws": "d", "state": { "headline": 1 } }, { "state": card("e") }] });
        let got = cards_from(&body);

        assert_eq!(
            got.keys().map(String::as_str).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(
            got.get("b").map(|found| found.headline.text.as_str()),
            Some("b")
        );
        assert!(got.get("b").is_some_and(|found| found.progress.is_none()));
        assert!(cards_from(&Value::Null).is_empty());
    }

    #[test]
    fn the_feed_reports_a_change_once_and_a_failure_once_per_message() {
        let feed = CardFeed::new(view_reader(
            &program(
                r#"echo '{"workspaces":[{"ws":"a","state":{"headline":{"key":"k","class":"rest","glyph":"g","color":"grey","text":"t"},"chips":[],"pending":[]}}]}'"#,
            ),
            5,
        ));

        assert_eq!(
            feed.read_once(),
            Change {
                changed: true,
                fault: None
            }
        );
        assert_eq!(
            feed.read_once(),
            Change {
                changed: false,
                fault: None
            }
        );
        assert_eq!(feed.current().len(), 1);

        let failing = CardFeed::new(view_reader(&program("echo boom >&2; exit 3"), 5));

        assert_eq!(
            failing.read_once().fault.as_deref(),
            Some("ob view sidebar: boom")
        );
        assert_eq!(failing.read_once(), Change::default());
    }

    #[test]
    fn a_read_past_its_limit_faults() {
        let slow = CardFeed::new(view_reader(&program("sleep 30"), 1));

        assert_eq!(
            slow.read_once().fault.as_deref(),
            Some("ob view sidebar: timed out")
        );
    }

    #[test]
    fn an_unknown_view_gives_no_cards_and_a_failed_read_keeps_the_last_ones() {
        let unknown = CardFeed::new(view_reader(
            &program("echo 'overbridge: no view sidebar' >&2; exit 1"),
            5,
        ));

        assert_eq!(unknown.read_once(), Change::default());

        let dir = tempfile::tempdir().expect("tempdir");
        let flag = dir.path().join("down");
        let script = format!(
            r#"if [ -e {flag} ]; then exit 2; fi; echo '{{"workspaces":[{{"ws":"a","state":{{"headline":{{"key":"k","class":"rest","glyph":"g","color":"grey","text":"t"}},"chips":[],"pending":[]}}}}]}}'"#,
            flag = flag.display()
        );
        let feed = CardFeed::new(view_reader(&program(&script), 5));

        assert!(feed.read_once().changed);
        std::fs::write(&flag, "").expect("flag");
        assert!(feed.read_once().fault.is_some());
        assert_eq!(feed.current().len(), 1);
    }
}
