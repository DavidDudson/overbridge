//! What `animate` moves, and the lists it leaves alone.

#[cfg(test)]
mod cases {
    use std::borrow::Cow;

    use ob_proto::agent::AgentState;
    use ob_sidebar::{BadgeIcon, Entry, Motion, Pace, PrRef, TabBadge, animate, glyph_for};
    use pretty_assertions::assert_eq;

    const STILL: Pace = Pace {
        motion: Motion::Off,
        frame_ms: 1000.0,
    };
    const MOVING: Pace = Pace {
        motion: Motion::WhileActive,
        frame_ms: 1000.0,
    };

    fn card(state: AgentState) -> Entry {
        Entry {
            tab: "w".to_owned(),
            glyph: glyph_for(Some(&state)).to_owned(),
            state: Some(state),
            ..Entry::default()
        }
    }

    fn glyph_at(entry: &Entry, now: f64) -> String {
        animate(std::slice::from_ref(entry), now, MOVING)[0]
            .glyph
            .clone()
    }

    fn glyph_at_pace(entry: &Entry, now: f64, frame_ms: f64) -> String {
        let pace = Pace {
            motion: Motion::WhileActive,
            frame_ms,
        };

        animate(std::slice::from_ref(entry), now, pace)[0]
            .glyph
            .clone()
    }

    #[test]
    fn a_busy_card_turns_a_quarter_each_frame_and_wraps() {
        let busy = card(AgentState::Busy);
        let seen: Vec<String> = [0.0, 999.0, 1000.0, 2000.0, 3000.0, 4000.0]
            .iter()
            .map(|now| glyph_at(&busy, *now))
            .collect();

        assert_eq!(
            seen,
            [
                "\u{f1456}",
                "\u{f1456}",
                "\u{f144d}",
                "\u{f1450}",
                "\u{f1453}",
                "\u{f1456}"
            ]
        );
        assert_eq!(
            animate(
                std::slice::from_ref(&busy),
                1000.0,
                Pace {
                    motion: Motion::WhileActive,
                    frame_ms: 500.0
                }
            )[0]
            .glyph,
            "\u{f1450}",
            "a shorter frame turns faster"
        );
    }

    #[test]
    fn waiting_background_and_unsaved_cards_pulse_between_two_glyphs() {
        let mut unsaved = card(AgentState::End);
        unsaved.marks.unsaved = true;
        let cases = [
            (
                "waiting",
                card(AgentState::Waiting),
                "\u{f02d7}",
                "\u{f009a}",
            ),
            ("bg", card(AgentState::Bg), "\u{f051f}", "\u{f199f}"),
            ("unsaved", unsaved, "\u{f0159}", "\u{f0241}"),
        ];

        for (name, entry, first, second) in cases {
            assert_eq!(glyph_at(&entry, 0.0), first, "{name} first half second");
            assert_eq!(glyph_at(&entry, 500.0), second, "{name} second half second");
        }
    }

    #[test]
    fn a_card_that_does_not_move_comes_back_untouched() {
        let mut faulted = card(AgentState::Busy);
        faulted.fault = Some("unreadable".to_owned());
        let mut ended = card(AgentState::End);
        let list = [
            card(AgentState::Idle),
            card(AgentState::Done),
            faulted,
            ended.clone(),
        ];

        assert!(matches!(animate(&list, 1000.0, MOVING), Cow::Borrowed(_)));

        ended.marks.unsaved = true;
        assert!(matches!(animate(&[ended], 1000.0, MOVING), Cow::Owned(_)));
    }

    #[test]
    fn off_keeps_every_card_as_it_was() {
        let list = [card(AgentState::Busy), card(AgentState::Waiting)];

        assert!(matches!(animate(&list, 1000.0, STILL), Cow::Borrowed(_)));
    }

    #[test]
    fn a_conflict_stamps_the_clock_so_its_chip_pulses() {
        let mut conflicted = card(AgentState::Idle);
        conflicted.prs = vec![PrRef {
            number: 7,
            status: "conflict".to_owned(),
        }];
        let mut busy = card(AgentState::Busy);
        busy.prs = conflicted.prs.clone();
        let mut listing = card(AgentState::Idle);
        listing.badge = Some(TabBadge {
            count: 1,
            icons: vec![BadgeIcon {
                icon: "a".to_owned(),
                alt: Some("b".to_owned()),
                color: "red".to_owned(),
                rank: 0,
            }],
            summary: None,
            at: None,
            each_color: false,
        });
        let list = [conflicted, busy, listing];
        let drawn = animate(&list, 1234.0, MOVING);
        let mut both = card(AgentState::Busy);
        both.badge = list[2].badge.clone();
        both.prs = list[0].prs.clone();
        let held = [both];
        let both = animate(&held, 1234.0, MOVING);

        assert_eq!(
            (
                both[0].at,
                both[0].badge.as_ref().and_then(|badge| badge.at)
            ),
            (Some(1234.0), Some(1234.0)),
            "a busy card with a conflict and a pulsing badge stamps both"
        );
        assert_eq!(
            glyph_at_pace(&card(AgentState::Busy), 1000.0, 0.0),
            "\u{f144d}",
            "a frame length of zero falls back to the default"
        );

        assert_eq!(drawn[0].at, Some(1234.0));
        assert_eq!(
            (drawn[1].at, drawn[1].glyph.as_str()),
            (Some(1234.0), "\u{f144d}")
        );
        assert_eq!(
            drawn[2].badge.as_ref().and_then(|badge| badge.at),
            Some(1234.0)
        );
    }
}
