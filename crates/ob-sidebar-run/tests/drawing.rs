//! How a draw looks (card view, looks, help) and what the world reports back (focus, finished commands).

#[cfg(test)]
mod cases {
    use ob_sidebar::{BoundKeys, HelpEntry, Layout, ToolCall};
    use ob_sidebar_run::{DrawReads, Drawing, Offered, Reach, Views};
    use pretty_assertions::assert_eq;

    fn views(dir: &tempfile::TempDir, setting: Layout) -> Views {
        Views::new(
            setting,
            dir.path().join("layout.json"),
            Reach {
                listed: Box::new(|_| Vec::new()),
                reload: Box::new(|| {}),
            },
        )
    }

    fn drawing(bound: BoundKeys) -> Drawing<'static> {
        Drawing::new(
            "@prs",
            Some("prs".to_owned()),
            "1.2.3".to_owned(),
            DrawReads {
                now_ms: Box::new(|| 5_000.0),
                offset_min: Box::new(|| 60.0),
                tool_calls: Box::new(|tab| {
                    (tab == "@prs").then(|| {
                        vec![ToolCall {
                            label: "Read".to_owned(),
                            at: 4_000.0,
                        }]
                    })
                }),
                bound: Box::new(move || (bound.clone(), Some("bad block".to_owned()))),
            },
        )
    }

    #[test]
    fn looks_carry_the_sort_the_version_and_the_zone_and_set_the_width_the_cards_follow() {
        let dir = tempfile::tempdir().expect("tempdir");
        let shown = views(&dir, Layout::Auto);
        let draw = drawing(BoundKeys::default());

        let narrow = draw.looks(&shown, 30);

        assert_eq!(
            (
                narrow.version.as_str(),
                narrow.offset_min,
                narrow.grouping,
                narrow.hidden
            ),
            ("1.2.3", 60.0, None, None)
        );
        assert!(draw.view(&shown, false).compact);

        let _wide = draw.looks(&shown, 120);

        assert!(!draw.view(&shown, false).compact);
    }

    #[test]
    fn the_own_card_expands_with_its_tool_calls_on_request() {
        let dir = tempfile::tempdir().expect("tempdir");
        let shown = views(&dir, Layout::Wide);
        let draw = drawing(BoundKeys::default());

        assert_eq!(draw.view(&shown, false).expanded, None);

        let full = draw.view(&shown, true);
        let expanded = full.expanded.expect("expanded");

        assert_eq!(
            (
                full.now,
                expanded.tab.as_str(),
                expanded.tool_calls,
                expanded.now
            ),
            (
                5_000.0,
                "@prs",
                Some(vec![ToolCall {
                    label: "Read".to_owned(),
                    at: 4_000.0
                }]),
                5_000.0
            )
        );
    }

    #[test]
    fn help_leads_with_the_pane_and_gives_the_group_key_only_when_groups_are_offered() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut shown = views(&dir, Layout::Wide);
        let bound = BoundKeys {
            panes: std::collections::BTreeMap::new(),
            sidebar: vec![HelpEntry {
                key: "F5".to_owned(),
                word: "deploy".to_owned(),
            }],
        };
        let draw = drawing(bound);
        let keys = |groups: &[ob_sidebar::HelpGroup]| {
            groups
                .iter()
                .flat_map(|group| group.entries.iter().map(|entry| entry.key.clone()))
                .collect::<Vec<_>>()
        };

        let before = keys(&draw.help(&shown));

        shown.offer(Offered {
            configured: vec!["team".to_owned()],
            sorts: Vec::new(),
            groups: vec!["team".to_owned()],
        });

        let after = keys(&draw.help(&shown));

        assert!(before.contains(&"F5".to_owned()));
        assert_eq!(after.len(), before.len() + 1);
    }
}
