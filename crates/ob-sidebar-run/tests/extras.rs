//! The poll's extras: the limits file and the decorators' rows on the cards.

#[cfg(test)]
mod cases {
    use std::collections::BTreeMap;

    use ob_sidebar::{DecorRecord, Entry, Extras as _, Section};
    use ob_sidebar_run::{Around, RootExtras, decorator_records};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn around(ids: Vec<String>) -> Around<'static> {
        Around {
            decorators: Box::new(move || ids.clone()),
            records: Box::new(|_ids| {
                let record: DecorRecord = serde_json::from_value(json!({ "rows": { "w": { "sort": 2.0, "group": "Team" } }, "error": "timed out" })).expect("record");

                BTreeMap::from([("rank".to_owned(), record)])
            }),
            working_hours: Box::new(|| Ok(None)),
            errors: Box::new(|| Ok(Some("hint".to_owned()))),
        }
    }

    fn list() -> Vec<Entry> {
        vec![
            Entry {
                tab: "@orch".to_owned(),
                section: Section::Orchestration,
                ..Entry::default()
            },
            Entry {
                tab: "w".to_owned(),
                section: Section::Workspaces,
                ..Entry::default()
            },
        ]
    }

    #[test]
    fn no_decorator_means_no_work() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut extras = RootExtras::new(dir.path().join("limits.json"), around(Vec::new()));

        assert!(
            extras
                .decorate(&list(), &json!({}))
                .expect("decorate")
                .is_none()
        );
        assert_eq!(extras.errors().expect("errors"), Some("hint".to_owned()));
    }

    #[test]
    fn a_decorator_marks_the_workspace_cards_and_its_error_reaches_the_footer() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut extras = RootExtras::new(
            dir.path().join("limits.json"),
            around(vec!["rank".to_owned()]),
        );
        let done = extras
            .decorate(&list(), &json!({ "workspaces": { "w": {} } }))
            .expect("decorate")
            .expect("decorated");
        let decor = done
            .list
            .iter()
            .find(|card| card.tab == "w")
            .and_then(|card| card.decor.clone())
            .expect("decor");

        assert_eq!(
            (
                decor.sort.get("rank").copied(),
                decor.group.get("rank").cloned()
            ),
            (Some(2.0), Some("Team".to_owned()))
        );
        assert!(
            done.list
                .iter()
                .find(|card| card.tab == "@orch")
                .is_some_and(|card| card.decor.is_none())
        );
        assert_eq!(done.error, Some("decorator rank: timed out".to_owned()));
    }

    #[test]
    fn records_are_the_readable_files_of_the_named_decorators() {
        let dir = tempfile::tempdir().expect("tempdir");

        std::fs::write(dir.path().join("rank.json"), r#"{ "error": "boom" }"#).expect("write");
        std::fs::write(dir.path().join("torn.json"), "{").expect("write");
        std::fs::write(dir.path().join("other.json"), "{}").expect("write");

        let read = decorator_records(dir.path(), &["rank", "torn", "gone"].map(str::to_owned));

        assert_eq!(read.keys().collect::<Vec<_>>(), ["rank"]);
    }

    #[test]
    fn limits_read_from_the_file_and_none_when_it_is_missing_or_not_an_object() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("limits.json");
        let mut extras = RootExtras::new(file.clone(), around(Vec::new()));

        assert!(extras.limits().expect("limits").is_none());
        std::fs::write(
            &file,
            r#"{ "at": 5, "fiveHour": { "pct": 40, "resetsAt": 99 } }"#,
        )
        .expect("write");

        let read = extras.limits().expect("limits").expect("some");

        assert_eq!(
            (
                read.at,
                read.five_hour.map(|limit| limit.pct),
                read.weekly.is_none()
            ),
            (5.0, Some(40.0), true)
        );
        std::fs::write(&file, "[]").expect("write");
        assert!(extras.limits().expect("limits").is_none());
    }
}
