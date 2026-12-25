//! The check queue as the cards show it: live tickets only, running apart from waiting, in queue order.

#[cfg(test)]
mod cases {
    use ob_sidebar_run::QueueRead;
    use pretty_assertions::assert_eq;

    fn put(dir: &std::path::Path, name: &str, body: &str) {
        std::fs::write(dir.join(name), body).expect("ticket");
    }

    fn ws(tickets: &[ob_sidebar::Ticket]) -> Vec<&str> {
        tickets.iter().map(|ticket| ticket.ws.as_str()).collect()
    }

    #[test]
    fn live_tickets_split_into_running_and_waiting_in_class_then_time_order() {
        let dir = tempfile::tempdir().expect("tempdir");

        put(
            dir.path(),
            "001-1.json",
            r#"{ "pid": 1, "ws": "late", "queuedAtMs": 300, "rank": 0 }"#,
        );
        put(
            dir.path(),
            "002-2.json",
            r#"{ "pid": 2, "ws": "urgent", "queuedAtMs": 400, "rank": 0, "runPid": 20 }"#,
        );
        put(
            dir.path(),
            "003-3.json",
            r#"{ "pid": 3, "ws": "dead", "queuedAtMs": 100, "rank": 0 }"#,
        );
        put(
            dir.path(),
            "004-4.json",
            r#"{ "pid": 4, "ws": "early", "queuedAtMs": 200, "rank": 0 }"#,
        );
        put(
            dir.path(),
            "005-5.json",
            r#"{ "pid": 5, "ws": "low", "queuedAtMs": 50, "rank": 1 }"#,
        );
        put(dir.path(), "junk.json", "not json");
        put(dir.path(), "order.state", "{}");

        let view = QueueRead::new(dir.path().to_path_buf(), Box::new(|pid| pid != 3)).read();

        assert_eq!(ws(&view.running), ["urgent"]);
        assert_eq!(ws(&view.waiting), ["early", "late", "low"]);
    }

    #[test]
    fn a_cards_checks_count_the_heavy_ones_apart() {
        let dir = tempfile::tempdir().expect("tempdir");

        put(
            dir.path(),
            "001-1.json",
            r#"{ "pid": 1, "ws": "a", "queuedAtMs": 1, "runPid": 10, "heavy": true }"#,
        );
        put(
            dir.path(),
            "002-2.json",
            r#"{ "pid": 2, "ws": "a", "queuedAtMs": 2 }"#,
        );
        put(
            dir.path(),
            "003-3.json",
            r#"{ "pid": 3, "ws": "a", "queuedAtMs": 3, "heavy": true }"#,
        );

        let view = QueueRead::new(dir.path().to_path_buf(), Box::new(|_pid| true)).read();
        let checks = ob_sidebar::checks_of(Some(&view), "a").expect("checks");

        assert_eq!(
            (
                checks.running,
                checks.heavy_running,
                checks.waiting,
                checks.heavy_waiting
            ),
            (1, 1, 2, 1)
        );
    }

    #[test]
    fn a_missing_queue_is_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        let view = QueueRead::new(dir.path().join("none"), Box::new(|_pid| true)).read();

        assert_eq!((view.running.len(), view.waiting.len()), (0, 0));
    }
}
