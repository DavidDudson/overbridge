//! The views: what the sort, group, focus and layout keys change.

#[cfg(test)]
mod cases {
    use std::cell::Cell;
    use std::rc::Rc;

    use ob_sidebar::{Entry, Layout, SidebarSort, ViewHost as _};
    use ob_sidebar_run::{Offered, Reach, Views};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn views(dir: &std::path::Path, setting: Layout, reloads: &Rc<Cell<usize>>) -> Views {
        let counted = Rc::clone(reloads);

        Views::new(
            setting,
            dir.join("sidebar-layout.json"),
            Reach {
                listed: Box::new(|_id| vec!["Team B".to_owned()]),
                reload: Box::new(move || counted.set(counted.get().saturating_add(1))),
            },
        )
    }

    fn offered() -> Offered {
        Offered {
            configured: vec!["rank".to_owned(), "team".to_owned()],
            sorts: vec!["rank".to_owned()],
            groups: vec!["team".to_owned()],
        }
    }

    fn entry(tab: &str, state: &str, key: &str, class: &str) -> Entry {
        serde_json::from_value(json!({ "tab": tab, "section": "workspaces", "glyph": "", "label": tab, "state": state, "card": { "headline": { "key": key, "class": class, "glyph": "g", "color": "grey", "text": key }, "chips": [], "pending": [] } })).expect("entry")
    }

    #[test]
    fn sort_and_group_keys_cycle_through_what_was_offered() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut shown = views(dir.path(), Layout::Auto, &Rc::new(Cell::new(0)));

        shown.offer(offered());

        let mut sorts = Vec::new();

        for _press in 0..5 {
            shown.cycle_sort();
            sorts.push(shown.sort().label());
        }

        assert_eq!(
            sorts,
            ["by status", "by age", "by rank", "a-z", "by status"]
        );

        shown.cycle_group();
        assert_eq!(shown.grouping(), Some("team"));
        shown.cycle_group();
        assert_eq!(shown.grouping(), None);

        shown.cycle_group();
        shown.offer(Offered {
            configured: Vec::new(),
            sorts: Vec::new(),
            groups: Vec::new(),
        });
        assert_eq!(
            (shown.grouping(), shown.sort().clone()),
            (None, SidebarSort::Status)
        );
    }

    #[test]
    fn the_focused_view_hides_what_is_working_and_keeps_the_own_tab() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut shown = views(dir.path(), Layout::Auto, &Rc::new(Cell::new(0)));
        let list = vec![
            entry("a", "busy", "run.working", "running"),
            entry("b", "busy", "run.working", "running"),
            entry("c", "waiting", "pending.plan", "pending"),
        ];

        assert_eq!(shown.arrange(&list, "b").hidden, 0);
        assert_eq!(shown.hidden(), None);

        shown.toggle_focus();

        let tabs: Vec<String> = shown
            .arrange(&list, "b")
            .list
            .into_iter()
            .map(|each| each.tab)
            .collect();

        assert_eq!(
            (tabs, shown.hidden()),
            (vec!["c".to_owned(), "b".to_owned()], Some(1))
        );
    }

    #[test]
    fn a_fold_keeps_the_first_card_survives_a_restart_and_opens_when_the_group_grows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut shown = views(dir.path(), Layout::Auto, &Rc::new(Cell::new(0)));
        let mut list = vec![
            entry("a", "busy", "run.working", "running"),
            entry("b", "busy", "run.working", "running"),
            entry("c", "busy", "run.working", "running"),
            entry("z", "waiting", "pending.plan", "pending"),
        ];
        let tabs = |shown: &Views, list: &[Entry], own: &str| -> Vec<String> {
            shown
                .arrange(list, own)
                .list
                .into_iter()
                .map(|each| each.tab)
                .collect()
        };

        // the draw before the key tells the view how many cards the group has
        assert_eq!(tabs(&shown, &list, "z"), ["z", "a", "b", "c"]);
        shown.toggle_fold("burning-tokens");
        assert_eq!(tabs(&shown, &list, "z"), ["z", "a"]);
        assert_eq!(tabs(&shown, &list, "c"), ["z", "a", "c"]);

        let restarted = views(dir.path(), Layout::Auto, &Rc::new(Cell::new(0)));

        assert_eq!(tabs(&restarted, &list, "z"), ["z", "a"]);

        list.push(entry("d", "busy", "run.working", "running"));
        assert_eq!(tabs(&shown, &list, "z"), ["z", "a", "b", "c", "d"]);
        list.pop();
        assert_eq!(tabs(&shown, &list, "z"), ["z", "a", "b", "c"]);

        shown.toggle_fold("burning-tokens");
        assert_eq!(tabs(&shown, &list, "z"), ["z", "a"]);
        shown.toggle_fold("burning-tokens");
        assert_eq!(tabs(&shown, &list, "z"), ["z", "a", "b", "c"]);
    }

    #[test]
    fn the_layout_key_keeps_a_choice_until_it_matches_the_setting_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut shown = views(dir.path(), Layout::Auto, &Rc::new(Cell::new(0)));
        let file = dir.path().join("sidebar-layout.json");

        assert_eq!(shown.layout(30), Layout::Auto);
        shown.toggle_layout();
        assert_eq!(
            std::fs::read_to_string(&file).expect("choice").trim_end(),
            "\"wide\""
        );
        assert_eq!(shown.layout(30), Layout::Wide);
        shown.toggle_layout();
        assert!(!file.exists(), "back to what auto draws at 30 columns");
        assert_eq!(shown.layout(30), Layout::Auto);
    }

    #[test]
    fn the_refresh_key_reads_the_bindings_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let reloads = Rc::new(Cell::new(0));
        let mut shown = views(dir.path(), Layout::Auto, &reloads);

        shown.reload_bindings();
        shown.reload_bindings();
        assert_eq!(reloads.get(), 2);
    }
}
