//! The facts a card is built from: the top cache, the record's marks and the hook's side files.

#[cfg(test)]
mod cases {
    use std::rc::Rc;

    use ob_sidebar_run::{CardFactsInputs, CardFactsReader};

    fn held(meta: std::path::PathBuf) -> impl Fn(&str) -> Option<Value> {
        move |ws| {
            let text = std::fs::read_to_string(meta.join(format!("top/{ws}.json"))).ok()?;

            serde_json::from_str(&text).ok()
        }
    }
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
    const NOW: f64 = 1_000_000_000_000.0;
    const DAY: f64 = 86_400_000.0;

    struct Rig {
        dir: tempfile::TempDir,
    }

    impl Rig {
        fn new() -> Self {
            let rig = Self {
                dir: tempfile::tempdir().expect("tempdir"),
            };

            rig.file("root/ws/repo/.git", "gitdir: ../../../git/repo\n");
            rig.file("git/repo/HEAD", &format!("{SHA}\n"));
            rig
        }

        fn file(&self, rel: &str, body: &str) {
            let path = self.dir.path().join(rel);

            std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
            std::fs::write(path, body).expect("write");
        }

        fn json(&self, rel: &str, body: &Value) {
            self.file(rel, &body.to_string());
        }

        fn reader(&self) -> CardFactsReader<'static> {
            self.reader_seeing(None)
        }

        fn reader_seeing(&self, view: Option<Value>) -> CardFactsReader<'static> {
            let view = view.map(Rc::new);

            CardFactsReader::new(
                self.dir.path().join("meta"),
                self.dir.path().join("root"),
                CardFactsInputs {
                    now_ms: Box::new(|| NOW),
                    head_time: Box::new(|_| Some(NOW - 432_000_000.0)),
                    idle_days: Box::new(|_| Some(3.0)),
                    machine: Box::new(move || view.clone()),
                    top: Box::new(held(self.dir.path().join("meta"))),
                },
            )
        }
    }

    #[test]
    fn a_cleanup_mark_shows_while_head_has_not_moved_and_no_pr_is_claimed() {
        let rig = Rig::new();
        let record = json!({ "repos": { "repo": { "branch": "b" } }, "cleanup": { "heads": { "repo": SHA }, "reason": "spike done", "items": ["#4"] } });

        assert_eq!(
            rig.reader().facts("ws", &record).cleanup.as_deref(),
            Some("spike done (filed #4)")
        );

        let moved = json!({ "repos": { "repo": { "branch": "b" } }, "cleanup": { "heads": { "repo": "f".repeat(40) }, "reason": "spike done" } });
        let claimed = json!({ "repos": { "repo": { "branch": "b", "pr": 3 } }, "cleanup": { "heads": { "repo": SHA }, "reason": "spike done" } });

        assert_eq!(rig.reader().facts("ws", &moved).cleanup, None);
        assert_eq!(rig.reader().facts("ws", &claimed).cleanup, None);
    }

    #[test]
    fn a_local_review_shows_its_summary_and_the_progress_file_gives_the_note() {
        let rig = Rig::new();
        let record = json!({ "repos": { "repo": {} }, "localReview": { "heads": { "repo": SHA }, "summary": "ready" } });

        rig.json("meta/top/ws.json", &json!({ "links": [], "at": 1 }));
        rig.json(
            "meta/progress/ws.json",
            &json!({ "review": { "at": NOW - 120_000.0, "findings": 3, "fixed": 2 } }),
        );

        let facts = rig.reader().facts("ws", &record);

        assert_eq!(
            (facts.local_review.as_deref(), facts.local_note.as_str()),
            (Some("ready"), "last review: 3 findings, 2 fixed, 2m ago")
        );
    }

    #[test]
    fn a_review_environment_names_its_held_findings() {
        let rig = Rig::new();
        let record =
            json!({ "repos": {}, "review": { "slug": "o/r", "pr": 9, "status": "ready" } });

        assert_eq!(
            rig.reader().facts("ws", &record).review_line.as_deref(),
            Some("review o/r#9 · ready")
        );
        rig.json("meta/review-held/ws.json", &json!({ "slug": "o/r", "pr": 9, "findings": [{ "severity": "nit", "keep": true }, { "severity": "nit" }] }));
        assert_eq!(
            rig.reader().facts("ws", &record).review_line.as_deref(),
            Some("review o/r#9 · 1/2 held")
        );
    }

    #[test]
    fn an_all_draft_workspace_idle_past_the_threshold_gets_the_icebox_hint() {
        let rig = Rig::new();
        let record = json!({ "repos": { "repo": {} } });

        rig.json("meta/top/ws.json", &json!({ "draftOnly": true, "prActiveAt": NOW - 345_600_000.0, "links": [], "at": NOW }));
        assert_eq!(
            rig.reader().facts("ws", &record).idle_hint.as_deref(),
            Some("draft PRs idle 4d · icebox?")
        );
        rig.json(
            "meta/agent/ws.json",
            &json!({ "state": "idle", "at": NOW - DAY }),
        );
        assert_eq!(rig.reader().facts("ws", &record).idle_hint, None);
    }

    #[test]
    fn a_misshapen_cache_is_a_fault_and_the_record_flags_come_through() {
        let rig = Rig::new();
        let record = json!({ "repos": {}, "admin": { "at": 1 }, "removeError": "boom", "removalBlocked": "merged-unsaved" });

        rig.json(
            "meta/top/ws.json",
            &json!({ "prsOpen": "yes", "links": [], "at": 1 }),
        );
        let view = json!({
            "priority": { "at": 1, "workspaces": { "ws": { "class": "c", "nice": 1, "background": false, "procs": 1, "stuck": 2, "backgroundPids": [] } } },
            "pressure": { "asleep": [{ "ws": "ws", "pids": [1] }] },
        });

        let facts = rig.reader_seeing(Some(view)).facts("ws", &record);

        assert_eq!(
            (
                facts.cache_fault.as_deref(),
                facts.admin,
                facts.remove_error.as_deref(),
                facts.removal_blocked.as_deref(),
                facts.priority_stuck,
                facts.asleep
            ),
            (
                Some("top cache: prsOpen is a string"),
                true,
                Some("boom"),
                Some("merged-unsaved"),
                true,
                true
            )
        );
    }

    #[test]
    fn a_task_list_shows_its_counts_and_a_workspace_without_one_shows_nothing() {
        let rig = Rig::new();
        let row = json!({ "id": 1, "title": "t", "kind": "task", "created": "t0" });

        assert_eq!(
            rig.reader()
                .facts("ws", &json!({ "repos": {}, "tasks": [row] }))
                .tasks
                .as_deref(),
            Some("1 left")
        );
        assert_eq!(
            rig.reader().facts("ws", &json!({ "repos": {} })).tasks,
            None
        );
    }
}
