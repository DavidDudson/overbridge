//! What wakes the pane between its timer's ticks.

#[cfg(test)]
mod cases {
    use std::fs;

    use ob_feed::link::pump;
    use ob_feed::{Feed, Update};
    use ob_sidebar_run::{StateWatch, is_change, stamp_of};
    use pretty_assertions::assert_eq;

    fn updates(stream: &[u8]) -> Vec<Update> {
        let mut seen = Vec::new();

        pump(&mut &*stream, &mut Feed::new(), &mut |update| {
            seen.push(update);
        })
        .unwrap();

        seen
    }

    #[test]
    fn a_changed_frame_is_a_change_and_the_greeting_is_not() {
        let seen = updates(b"event: changed\nid: 2\ndata: {\"key\":\"state\",\"seq\":2}\n\n");

        assert_eq!(seen, [Update::Changed("state".to_owned())]);
        assert!(is_change(&seen[0]));
        assert!(is_change(&Update::Reload));
        assert!(!is_change(&Update::Hello(1)));
        assert!(!is_change(&Update::Changed("applogs".to_owned())));
    }

    #[test]
    fn the_state_file_wakes_only_when_it_changes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("state.json");
        let mut watch = StateWatch::default();

        assert!(
            !watch.changed(stamp_of(&file)),
            "the first look is the baseline"
        );
        assert!(!watch.changed(stamp_of(&file)), "still missing");

        fs::write(&file, "{}").unwrap();
        assert!(watch.changed(stamp_of(&file)), "created");
        assert!(!watch.changed(stamp_of(&file)), "untouched");

        fs::write(&file, "{\"a\":1}").unwrap();
        assert!(watch.changed(stamp_of(&file)), "rewritten");

        fs::remove_file(&file).unwrap();
        assert!(watch.changed(stamp_of(&file)), "removed");
    }
}
