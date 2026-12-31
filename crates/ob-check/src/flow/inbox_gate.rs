//! A new check waits until the workspace's inbox messages are acknowledged.

use ob_fs::inbox::Event;

/// Why a new check may not start: every message still to acknowledge, and how to.
pub(super) fn refusal(events: &[Event], next_major: bool, ws: Option<&str>) -> Option<String> {
    let pending: Vec<String> = events
        .iter()
        .filter(|event| next_major && event.awaits_ack())
        .map(|event| {
            let summary: String = event
                .summary
                .chars()
                .filter(|char| !char.is_control())
                .collect();

            let unread = event.read_at_ms.map_or(" (unread)", |_| "");

            format!("  {} [{}]{unread} {summary}", event.id, event.category())
        })
        .collect();

    let ws = ws.map_or_else(String::new, |ws| format!(" --ws {ws}"));

    (!pending.is_empty()).then(|| {
        format!(
            "check refused: inbox messages are not acknowledged:\n{}\n`overbridge inbox ls --json{ws}` shows their text and marks nothing. Acknowledge them with `overbridge inbox ack <id>...{ws}` (or `--all`), then run this check again. An unread one cannot be acknowledged until it is delivered: the agent gets it on its own, or with `overbridge inbox read{ws}`.",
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
        assert_eq!(
            refusal(&[event(category)], next_major, None).is_some(),
            refused
        );
    }

    #[test]
    fn an_acknowledged_message_does_not_refuse() {
        let mut acked = event("message");
        acked.acked_at_ms = Some(2);

        assert_eq!(refusal(&[acked], true, None), None);
    }

    #[test]
    fn the_refusal_names_each_message_and_how_to_acknowledge_it() {
        assert_eq!(
            refusal(&[event("message")], true, Some("w2")).expect("refused"),
            "check refused: inbox messages are not acknowledged:\n  e1 [message] (unread) anotice\n`overbridge inbox ls --json --ws w2` shows their text and marks nothing. Acknowledge them with `overbridge inbox ack <id>... --ws w2` (or `--all`), then run this check again. An unread one cannot be acknowledged until it is delivered: the agent gets it on its own, or with `overbridge inbox read --ws w2`."
        );
    }
}
