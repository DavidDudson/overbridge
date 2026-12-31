//! A new check waits until the workspace's inbox messages are acknowledged.

use ob_fs::inbox::Event;

/// Why a new check may not start: every message still to acknowledge, and how to.
pub(super) fn refusal(events: &[Event], next_major: bool) -> Option<String> {
    let pending: Vec<String> = events
        .iter()
        .filter(|event| next_major && event.awaits_ack())
        .map(|event| {
            let summary: String = event
                .summary
                .chars()
                .filter(|char| !char.is_control())
                .collect();

            format!("  {} [{}] {summary}", event.id, event.category())
        })
        .collect();

    (!pending.is_empty()).then(|| {
        format!(
            "check refused: inbox messages are not acknowledged:\n{}\nRead them with `overbridge inbox read`, then run `overbridge inbox ack <id>...` (or `--all`) and run this check again.",
            pending.join("\n")
        )
    })
}

#[cfg(test)]
mod tests {
    use ob_fs::inbox::Event;
    use rstest::rstest;

    use super::refusal;

    fn event(category: &str) -> Event {
        Event::new(
            "e1".into(),
            category,
            1,
            "a\u{1b}notice".into(),
            String::new(),
        )
        .expect("event")
    }

    #[rstest]
    #[case::a_message("message", true, true)]
    #[case::a_notice("info", true, true)]
    #[case::a_check_result("check-result", true, false)]
    #[case::a_finished_agent("agent-done", true, false)]
    #[case::before_the_next_major("message", false, false)]
    fn only_a_message_that_needs_an_acknowledgement_refuses(
        #[case] category: &str,
        #[case] next_major: bool,
        #[case] refused: bool,
    ) {
        assert_eq!(refusal(&[event(category)], next_major).is_some(), refused);
    }

    #[test]
    fn an_acknowledged_message_does_not_refuse() {
        let mut acked = event("message");
        acked.acked_at_ms = Some(2);

        assert_eq!(refusal(&[acked], true), None);
    }

    #[test]
    fn the_refusal_names_each_message_and_how_to_acknowledge_it() {
        assert_eq!(
            refusal(&[event("message")], true).expect("refused"),
            "check refused: inbox messages are not acknowledged:\n  e1 [message] anotice\nRead them with `overbridge inbox read`, then run `overbridge inbox ack <id>...` (or `--all`) and run this check again."
        );
    }
}
