//! The badge of each orchestration tab, from the caches and records it reads.

#[cfg(test)]
mod cases {
    use ob_sidebar::{QueueView, TabBadge};
    use ob_sidebar_run::{BadgeSources, Silence, TabBadges, Waiting};
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    const OK: &str = "\u{f05e0}";
    const ALERT: &str = "\u{f0028}";
    const FAIL: &str = "\u{f0159}";
    const PENDING: &str = "\u{f0996}";
    const UNKNOWN: &str = "\u{f0766}";
    const FLASH: &str = "\u{f0241}";
    const SYNC: &str = "\u{f04e6}";
    const COMMENTS: &str = "\u{f0188}";
    const HOURGLASS: &str = "\u{f051f}";
    const HAND: &str = "\u{f0e47}";

    fn badges(files: Vec<(&'static str, Value)>, silenced: &'static str) -> TabBadges<'static> {
        let store =
            json!({"items": {silenced: {"state": "silenced", "at": "2026-01-01T00:00:00Z"}}});

        let held = files
            .iter()
            .find(|(file, _)| *file == "worklist.json")
            .map(|(_, raw)| raw.clone());

        let lists = files.clone();

        TabBadges::new(BadgeSources {
            worklist: Box::new(move || held.clone()),
            list: Box::new(move |kind| {
                let name = format!("prlist-{kind}.json");

                lists
                    .iter()
                    .find(|(file, _)| *file == name)
                    .map(|(_, raw)| raw.clone())
            }),
            read: Box::new(move |name| {
                files
                    .iter()
                    .find(|(file, _)| *file == name)
                    .map(|(_, raw)| raw.clone())
            }),
            silence: Box::new(move || Silence::new(store.clone(), json!({}))),
            requests: Box::new(|| {
                Some(Waiting {
                    count: 3,
                    tainted: 1,
                })
            }),
            reviews: Box::new(|| Some(2)),
        })
    }

    /// The glyphs of a badge; none when the tab has no badge.
    fn glyphs(badge: Option<TabBadge>) -> Vec<String> {
        badge.map_or_default(|found| found.icons.into_iter().map(|icon| icon.icon).collect())
    }

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    fn queue(running: usize, waiting: usize) -> QueueView {
        let tickets = |count: usize| vec![json!({"ws": "a"}); count];

        serde_json::from_value(json!({"running": tickets(running), "waiting": tickets(waiting)}))
            .unwrap_or_default()
    }

    #[test]
    fn pull_requests_show_my_stages_then_the_reviews_asked_of_me() {
        let files = vec![
            (
                "prlist-prs.json",
                json!({"rows": [
                    {"url": "u1", "mergeable": "CONFLICTING"},
                    {"url": "u2"},
                    {"url": "u3", "merged": true},
                ]}),
            ),
            (
                "prlist-reviews.json",
                json!({"rows": [{"url": "u4", "ci": "failure"}, {"url": "u5"},
                                {"url": "u6", "reviewRequested": false}]}),
            ),
        ];
        let badge = badges(files, "").read("@prs", None);

        assert_eq!(
            badge
                .as_ref()
                .map(|found| (found.count, found.summary.clone())),
            Some((4, Some(format!("{FLASH}1 {OK}1 {COMMENTS}2"))))
        );
        assert_eq!(glyphs(badge), strings(&[FLASH, FAIL, OK, OK]));
    }

    #[test]
    fn a_silenced_row_is_left_out() {
        let files = vec![(
            "prlist-reviews.json",
            json!({"rows": [{"url": "quiet", "ci": "failure"}, {"url": "loud"}]}),
        )];
        assert_eq!(
            glyphs(badges(files, "quiet").read("@prs", None)),
            strings(&[OK])
        );
    }

    #[test]
    fn a_missing_cache_has_no_badge() {
        assert_eq!(badges(Vec::new(), "").read("@prs", None), None);
        assert_eq!(badges(Vec::new(), "").read("@work", None), None);
    }

    #[test]
    fn work_shows_each_open_item_by_what_it_waits_on() {
        let item = |id: &str, status: &str, blocked: &[&str]| {
            json!({"repo": "r", "id": id, "title": "t", "url": id, "updatedAt": "x",
                   "status": status, "blockedBy": blocked, "labels": []})
        };
        let rows = json!({"rows": [
            item("1", "todo", &[]),
            item("2", "todo", &["r#1"]),
            item("3", "done", &[]),
            item("4", "in-progress", &[]),
            item("5", "blocked", &[]),
            json!({"id": "not a row"}),
        ]});
        let badge = badges(vec![("worklist.json", rows)], "").read("@work", None);

        assert_eq!(glyphs(badge), strings(&[ALERT, PENDING, UNKNOWN, OK]));
    }

    #[test]
    fn an_unknown_work_list_has_no_badge() {
        assert_eq!(badges(Vec::new(), "").read("@work", None), None);
    }

    #[test]
    fn requests_and_local_reviews_count_what_waits_on_the_user() {
        let tabs = badges(Vec::new(), "");
        assert_eq!(
            glyphs(tabs.read("@requests", None)),
            strings(&[ALERT, HAND, HAND])
        );
        assert_eq!(
            glyphs(tabs.read("@local-review", None)),
            strings(&[HAND, HAND])
        );
    }

    #[test]
    fn a_heavy_check_is_purple_on_the_queue_tab() {
        let queue = serde_json::from_value(json!({
            "running": [{"ws": "a", "heavy": true}, {"ws": "b"}],
            "waiting": [{"ws": "c", "heavy": true}],
        }))
        .unwrap_or_default();
        let badge = badges(Vec::new(), "").read("@perf", Some(&queue));

        assert_eq!(
            badge.map(|found| (
                found.each_color,
                found
                    .icons
                    .into_iter()
                    .map(|icon| icon.color)
                    .collect::<Vec<_>>()
            )),
            Some((true, strings(&["yellow", "purple", "purple"])))
        );
    }

    #[test]
    fn the_check_queue_shows_running_then_waiting_checks() {
        let tabs = badges(Vec::new(), "");
        assert_eq!(
            glyphs(tabs.read("@perf", Some(&queue(1, 2)))),
            strings(&[SYNC, HOURGLASS, HOURGLASS])
        );
        assert_eq!(tabs.read("@perf", Some(&queue(0, 0))), None);
        assert_eq!(tabs.read("@root", Some(&queue(1, 0))), None);
    }
}
