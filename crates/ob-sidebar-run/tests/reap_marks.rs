//! The reap marks the keep tick publishes, read by every sidebar.

#[cfg(test)]
mod cases {
    use std::collections::{BTreeMap, BTreeSet};

    use ob_sidebar::Reaped;
    use ob_sidebar_run::read_reap_marks;
    use pretty_assertions::assert_eq;

    fn publish(dir: &std::path::Path, at: u64) {
        std::fs::write(
            dir.join("reap.json"),
            format!(r#"{{"at":{at},"unsaved":["w2"],"faults":{{"w3":"boom"}}}}"#),
        )
        .unwrap_or_else(|error| panic!("{error}"));
    }

    fn marks() -> Reaped {
        Reaped {
            unsaved: BTreeSet::from(["w2".to_owned()]),
            faults: BTreeMap::from([("w3".to_owned(), "boom".to_owned())]),
        }
    }

    #[test]
    fn two_sidebars_read_the_one_result_the_tick_published() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));

        publish(dir.path(), 1_000);

        assert_eq!(read_reap_marks(dir.path(), 1_010.0), marks());
        assert_eq!(read_reap_marks(dir.path(), 1_020.0), marks());
    }

    #[test]
    fn marks_older_than_a_minute_or_unreadable_show_nothing() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));

        publish(dir.path(), 1_000);
        assert_eq!(read_reap_marks(dir.path(), 61_000.0), marks());
        assert_eq!(read_reap_marks(dir.path(), 61_001.0), Reaped::default());
        std::fs::write(dir.path().join("reap.json"), "{nope")
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(read_reap_marks(dir.path(), 1_000.0), Reaped::default());
        drop(dir);
        assert_eq!(
            read_reap_marks(std::path::Path::new("/nonexistent-reap-dir"), 1_000.0),
            Reaped::default()
        );
    }
}
