//! The reap marks the keep tick publishes, read by every sidebar.

#[cfg(test)]
mod cases {
    use std::collections::{BTreeMap, BTreeSet};

    use ob_sidebar::Reaped;
    use ob_sidebar_run::read_reap_marks;
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    fn view(at: u64) -> Value {
        json!({ "reap": { "at": at, "unsaved": ["w2"], "faults": { "w3": "boom" } } })
    }

    fn marks() -> Reaped {
        Reaped {
            unsaved: BTreeSet::from(["w2".to_owned()]),
            faults: BTreeMap::from([("w3".to_owned(), "boom".to_owned())]),
        }
    }

    #[test]
    fn marks_show_for_a_minute_after_the_tick() {
        assert_eq!(read_reap_marks(Some(&view(1_000)), 61_000.0), marks());
        assert_eq!(
            read_reap_marks(Some(&view(1_000)), 61_001.0),
            Reaped::default()
        );
    }

    #[test]
    fn no_server_or_no_tick_yet_shows_nothing() {
        assert_eq!(read_reap_marks(None, 1_000.0), Reaped::default());
        assert_eq!(
            read_reap_marks(Some(&json!({ "reap": null })), 1_000.0),
            Reaped::default()
        );
    }
}
