//! Which workspaces the list shows: hidden, review, local review and watched.

#[cfg(test)]
mod cases {
    use std::path::Path;

    use ob_sidebar_run::{Listing, ListingInputs};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    const NOW: u64 = 1_700_000_000_000;

    fn listing() -> Listing<'static> {
        Listing::new(
            "/ws".into(),
            ListingInputs {
                now_ms: Box::new(|| NOW),
                alive: Box::new(|pid| pid == 7),
                head_of: Box::new(|tree: &Path| {
                    (tree == Path::new("/ws/rev/app")).then(|| "abc".to_owned())
                }),
                layers: Box::new(|_repo, _branch| Vec::new()),
            },
        )
    }

    fn flags(listing: &Listing<'_>, state: &serde_json::Value) -> Vec<(String, bool, bool, bool)> {
        listing
            .records(state)
            .into_iter()
            .map(|record| (record.ws, record.hidden, record.review, record.local_review))
            .collect()
    }

    #[test]
    fn iced_and_removing_workspaces_are_hidden_and_a_dead_worker_does_not_hide() {
        let state = json!({ "workspaces": {
            "iced": { "iceboxed": { "since": "2026-01-01T00:00:00Z" } },
            "live": { "removing": { "since": "2020-01-01T00:00:00Z", "pid": 7 } },
            "dead": { "removing": { "since": "2020-01-01T00:00:00Z", "pid": 8 } },
            "fresh": { "removing": { "since": "2023-11-14T22:13:10Z" } },
            "stale": { "removing": { "since": "2023-11-14T22:00:00Z" } },
            "plain": {},
        } });
        let mut hidden: Vec<String> = flags(&listing(), &state)
            .into_iter()
            .filter(|row| row.1)
            .map(|row| row.0)
            .collect();

        hidden.sort();
        assert_eq!(hidden, ["fresh", "iced", "live"]);
    }

    #[test]
    fn a_local_review_waits_only_while_its_head_is_unmoved_and_it_has_no_pr() {
        let state = json!({ "workspaces": {
            "rev": { "localReview": { "heads": { "app": "abc" } }, "repos": { "app": { "branch": "b" } } },
            "moved": { "localReview": { "heads": { "app": "zzz" } }, "repos": { "app": {} } },
            "shipped": { "localReview": { "heads": { "app": "abc" } }, "repos": { "app": { "pr": 3 } } },
            "env": { "review": { "slug": "o/r", "pr": 1 } },
        } });
        let got = flags(&listing(), &state);

        assert_eq!(
            got.iter()
                .filter(|row| row.3)
                .map(|row| row.0.as_str())
                .collect::<Vec<_>>(),
            ["rev"]
        );
        assert_eq!(
            got.iter()
                .filter(|row| row.2)
                .map(|row| row.0.as_str())
                .collect::<Vec<_>>(),
            ["env"]
        );
    }

    #[test]
    fn an_approved_local_review_stops_waiting_until_it_is_marked_again() {
        let rev = |at: &str| {
            json!({
                "reviewApproved": { "rev": "t1" },
                "workspaces": { "rev": { "localReview": { "at": at, "heads": { "app": "abc" } }, "repos": { "app": {} } } },
            })
        };

        assert!(!flags(&listing(), &rev("t1"))[0].3);
        assert!(flags(&listing(), &rev("t2"))[0].3);
    }

    #[test]
    fn a_workspace_is_watched_while_it_holds_the_watched_branch() {
        let state = json!({
            "version": 1,
            "workspaces": { "a": { "repos": { "app": { "branch": "feat" } } }, "b": { "repos": { "app": { "branch": "other" } } } },
            "watching": { "o/app#5": { "ws": "a", "repo": "app", "branch": "feat", "pr": 5, "slug": "o/app", "since": "2026-01-01T00:00:00Z", "noticedAt": "2026-01-01T00:00:00Z" } },
        });
        let watched = listing().watched(&state);

        assert_eq!(watched.into_iter().collect::<Vec<_>>(), ["a"]);
        assert!(listing().watched(&json!({ "watching": 4 })).is_empty());
    }
}
