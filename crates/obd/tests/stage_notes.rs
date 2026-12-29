//! The stage-track writer: one `stage` history record per move of a workspace's bar.

#[cfg(test)]
mod cases {
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use ob_view::cards::Progress;
    use obd::stage_notes::{StageNotes, stage_record, tracked_stage};
    use pretty_assertions::assert_eq;

    fn bar(current: &str, mergeable: bool) -> Progress {
        Progress {
            current: current.to_owned(),
            mergeable,
            ..Progress::default()
        }
    }

    fn notes(meta: &Path, clock: &Arc<AtomicU64>) -> StageNotes {
        let clock = Arc::clone(clock);

        StageNotes::new(
            meta.to_path_buf(),
            Box::new(move || clock.load(Ordering::SeqCst)),
        )
    }

    fn history(meta: &Path, ws: &str) -> String {
        fs::read_to_string(meta.join("history").join(format!("{ws}.jsonl"))).unwrap_or_default()
    }

    #[test]
    fn the_tracked_stage_is_mergeable_once_the_bar_is() {
        let table = [
            (bar("check", false), "check"),
            (bar("ci-fix", true), "mergeable"),
        ];

        for (progress, want) in table {
            assert_eq!(tracked_stage(&progress), want);
        }
    }

    #[test]
    fn a_record_is_made_only_for_a_new_stage() {
        let table = [
            ("check", None, true),
            ("check", Some("plan"), true),
            ("check", Some("check"), false),
        ];

        for (stage, recorded, made) in table {
            assert_eq!(
                stage_record(stage, None, recorded, 5).is_some(),
                made,
                "{stage}"
            );
        }
    }

    #[test]
    fn moves_are_appended_with_the_stage_they_left() {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(AtomicU64::new(1_000));
        let mut tracker = notes(dir.path(), &clock);

        tracker.note("ws1", &bar("plan", false), false);
        tracker.note("ws1", &bar("plan", false), false);
        clock.store(2_000, Ordering::SeqCst);
        tracker.note("ws1", &bar("check", false), false);
        clock.store(3_000, Ordering::SeqCst);
        tracker.note("ws1", &bar("check", true), false);

        assert_eq!(
            history(dir.path(), "ws1"),
            concat!(
                "{\"kind\":\"stage\",\"at\":1000,\"stage\":\"plan\"}\n",
                "{\"kind\":\"stage\",\"at\":2000,\"stage\":\"check\",\"from\":\"plan\"}\n",
                "{\"kind\":\"stage\",\"at\":3000,\"stage\":\"mergeable\",\"from\":\"check\"}\n",
            )
        );
    }

    #[test]
    fn a_record_carries_the_state_of_the_cell_it_entered() {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(AtomicU64::new(1_000));
        let mut cells = vec!["done".to_owned(); 16];

        cells[3] = "running".to_owned();

        let progress = Progress {
            cells,
            ..bar("check-fix", false)
        };

        notes(dir.path(), &clock).note("ws1", &progress, false);
        assert_eq!(
            history(dir.path(), "ws1"),
            "{\"kind\":\"stage\",\"at\":1000,\"stage\":\"check-fix\",\"cell\":\"running\"}\n"
        );
    }

    #[test]
    fn a_second_sidebar_does_not_record_the_move_again() {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(AtomicU64::new(1_000));

        notes(dir.path(), &clock).note("ws1", &bar("plan", false), false);
        clock.store(2_000, Ordering::SeqCst);
        notes(dir.path(), &clock).note("ws1", &bar("plan", false), false);

        assert_eq!(
            history(dir.path(), "ws1"),
            "{\"kind\":\"stage\",\"at\":1000,\"stage\":\"plan\"}\n"
        );
    }

    #[test]
    fn a_held_lock_defers_the_record_to_the_next_poll() {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(AtomicU64::new(1_000));
        let lock = dir.path().join("progress").join("ws1.stage.json.lock");
        fs::create_dir_all(&lock).unwrap();
        let mut tracker = notes(dir.path(), &clock);

        tracker.note("ws1", &bar("plan", false), false);
        assert_eq!(history(dir.path(), "ws1"), "");

        fs::remove_dir(&lock).unwrap();
        tracker.note("ws1", &bar("plan", false), false);
        assert_eq!(
            history(dir.path(), "ws1"),
            "{\"kind\":\"stage\",\"at\":1000,\"stage\":\"plan\"}\n"
        );
    }
    #[test]
    fn a_view_without_the_pr_data_does_not_move_a_stage_judged_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(AtomicU64::new(1_000));
        let mut full = notes(dir.path(), &clock);
        let mut bare = notes(dir.path(), &clock);

        for _ in 0..3 {
            full.note("ws1", &bar("check-fix", false), true);
            bare.note("ws1", &bar("plan", false), false);
        }

        assert_eq!(
            history(dir.path(), "ws1"),
            "{\"kind\":\"stage\",\"at\":1000,\"stage\":\"check-fix\"}\n"
        );
    }

    #[test]
    fn a_full_view_that_agrees_with_a_bare_record_takes_the_mark_over() {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(AtomicU64::new(1_000));
        let mut bare = notes(dir.path(), &clock);

        bare.note("ws1", &bar("plan", false), false);
        clock.store(2_000, Ordering::SeqCst);
        notes(dir.path(), &clock).note("ws1", &bar("plan", false), true);
        bare.note("ws1", &bar("check", false), false);

        assert_eq!(
            history(dir.path(), "ws1"),
            "{\"kind\":\"stage\",\"at\":1000,\"stage\":\"plan\"}\n"
        );
    }
}
