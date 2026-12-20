//! When a listed row counts as silenced.

#[cfg(test)]
mod cases {
    use ob_sidebar_run::Silence;
    use serde_json::{Value, json};

    fn store(state: &str) -> Value {
        json!({"items": {"u": {"state": state, "at": "2026-02-01T00:00:00Z"}}})
    }

    fn mentions(at: &str) -> Value {
        json!({"mentions": {"u": at}})
    }

    #[test]
    fn a_row_is_silenced_until_a_later_mention() {
        let row = json!({"url": "u"});
        let cases = [
            (store("silenced"), json!({}), true),
            (store("silenced"), mentions("2026-01-01T00:00:00Z"), true),
            (store("silenced"), mentions("2026-03-01T00:00:00Z"), false),
            (store("unsilenced"), json!({}), false),
            (json!({}), json!({}), false),
            (
                json!({"items": {"u": {"state": "bogus", "at": "x"}}}),
                json!({}),
                false,
            ),
        ];

        for (items, found, expected) in cases {
            assert_eq!(Silence::new(items, found).is_silenced(&row), expected);
        }
    }

    #[test]
    fn a_team_review_starts_silenced_at_its_first_sighting() {
        let team = |seen: Option<&str>| {
            seen.map_or_else(
                || json!({"url": "u", "group": "team"}),
                |at| json!({"url": "u", "group": "team", "seenAt": at}),
            )
        };
        let none = json!({});
        let cases = [
            (team(Some("2026-02-01T00:00:00Z")), none.clone(), true),
            (
                team(Some("2026-02-01T00:00:00Z")),
                mentions("2026-03-01T00:00:00Z"),
                false,
            ),
            (team(None), none, true),
            (team(None), mentions("2026-03-01T00:00:00Z"), false),
        ];

        for (row, found, expected) in cases {
            assert_eq!(Silence::new(json!({}), found).is_silenced(&row), expected);
        }
    }
}
