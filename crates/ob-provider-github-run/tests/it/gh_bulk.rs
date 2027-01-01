//! Store behaviour: hits, stale serving, batching, holds, invalidation and eviction, with a scripted GitHub and a hand-moved clock.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::common::{Rig, aliases, issue_node, pr_node, rig_with, world};
use ob_forge::{GhRequest, Need, Source};
use ob_ghcli::RateBudget;
use ob_provider_github_run::{
    GhBulkPolicy, GhError, GhFailure, Held, ListValue, ReadError, ReadOptions, handle_invalidate,
    handle_read, parse_invalidation, run_gh_request, ttl_of,
};
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

const SHA: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";

fn sources(row: &ob_provider_github_run::BulkReply) -> Vec<(u64, Source)> {
    row.items
        .iter()
        .map(|(number, index)| (*number, index.source))
        .collect()
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(100)).await;
}

#[tokio::test(start_paused = true)]
async fn a_second_read_is_a_hit_and_costs_no_call() {
    let rig = rig_with(
        world(vec![issue_node(1, "OPEN")], 4000),
        GhBulkPolicy::default(),
    );
    let first = rig
        .bulk
        .read("o/r", &[1], &ReadOptions::new(Need::Meta))
        .await;
    rig.advance(5_000);
    let second = rig
        .bulk
        .read("o/r", &[1], &ReadOptions::new(Need::Meta))
        .await;
    assert_eq!(sources(&first), vec![(1, Source::Live)]);
    assert_eq!(
        (sources(&second), second.items[&1].age_ms),
        (vec![(1, Source::Cache)], 5_000)
    );
    assert_eq!(rig.fake.count(), 1);
    let stats = rig.bulk.stats();
    assert_eq!(
        (
            stats.calls,
            stats.hits,
            stats.misses,
            stats.items,
            stats.points,
            stats.remaining
        ),
        (1, 1, 1, 1, 1, Some(4000))
    );
}

#[tokio::test(start_paused = true)]
async fn misses_started_together_share_one_query() {
    let rig = rig_with(
        world(
            vec![
                issue_node(1, "OPEN"),
                issue_node(2, "OPEN"),
                issue_node(3, "OPEN"),
            ],
            4000,
        ),
        GhBulkPolicy::default(),
    );
    let options = ReadOptions::new(Need::Meta);
    let (first, second) = tokio::join!(
        rig.bulk.read("o/r", &[1, 2], &options),
        rig.bulk.read("o/r", &[2, 3], &options)
    );
    assert_eq!(rig.fake.count(), 1);
    assert_eq!(aliases(&rig.fake.query_at(0)), vec![1, 2, 3]);
    assert_eq!((first.items.len(), second.items.len()), (2, 2));
}

#[tokio::test(start_paused = true)]
async fn a_big_read_is_paged_forty_at_a_time() {
    let nodes: Vec<Value> = (1..=85).map(|number| issue_node(number, "OPEN")).collect();
    let rig = rig_with(world(nodes, 4000), GhBulkPolicy::default());
    let numbers: Vec<u64> = (1..=85).collect();
    let reply = rig
        .bulk
        .read("o/r", &numbers, &ReadOptions::new(Need::Meta))
        .await;
    let pages: Vec<usize> = (0..rig.fake.count())
        .map(|index| aliases(&rig.fake.query_at(index)).len())
        .collect();
    assert_eq!(
        (pages, reply.items.len(), reply.error),
        (vec![40, 40, 5], 85, None)
    );
}

#[tokio::test(start_paused = true)]
async fn an_old_open_item_is_served_stale_while_one_refetch_runs() {
    let rig = rig_with(
        world(vec![issue_node(1, "OPEN")], 4000),
        GhBulkPolicy::default(),
    );
    rig.bulk
        .read("o/r", &[1], &ReadOptions::new(Need::Meta))
        .await;
    rig.advance(11 * 60_000);
    let reply = rig
        .bulk
        .read("o/r", &[1], &ReadOptions::new(Need::Meta))
        .await;
    assert_eq!(sources(&reply), vec![(1, Source::Stale)]);
    settle().await;
    assert_eq!(rig.fake.count(), 2);
    let again = rig
        .bulk
        .read("o/r", &[1], &ReadOptions::new(Need::Meta))
        .await;
    assert_eq!(
        (sources(&again), again.items[&1].age_ms),
        (vec![(1, Source::Cache)], 0)
    );
    assert_eq!(rig.bulk.stats().stale, 1);
}

#[tokio::test(start_paused = true)]
async fn past_the_stale_window_a_read_waits_for_github() {
    let rig = rig_with(
        world(vec![issue_node(1, "OPEN")], 4000),
        GhBulkPolicy::default(),
    );
    rig.bulk
        .read("o/r", &[1], &ReadOptions::new(Need::Meta))
        .await;
    rig.advance(71 * 60_000);
    let reply = rig
        .bulk
        .read("o/r", &[1], &ReadOptions::new(Need::Meta))
        .await;
    assert_eq!(sources(&reply), vec![(1, Source::Live)]);
}

#[tokio::test(start_paused = true)]
async fn a_merged_pr_is_kept_for_good() {
    let rig = rig_with(
        world(vec![pr_node(5, "MERGED", "SUCCESS", SHA)], 4000),
        GhBulkPolicy::default(),
    );
    rig.bulk
        .read("o/r", &[5], &ReadOptions::new(Need::State))
        .await;
    rig.advance(30 * 24 * 3_600_000);
    let reply = rig
        .bulk
        .read("o/r", &[5], &ReadOptions::new(Need::State))
        .await;
    assert_eq!(
        (sources(&reply), rig.fake.count()),
        (vec![(5, Source::Cache)], 1)
    );
}

#[tokio::test(start_paused = true)]
async fn live_state_ages_faster_while_checks_are_pending() {
    let rig = rig_with(
        world(
            vec![
                pr_node(5, "OPEN", "PENDING", SHA),
                pr_node(6, "OPEN", "SUCCESS", SHA),
            ],
            4000,
        ),
        GhBulkPolicy::default(),
    );
    let options = ReadOptions::new(Need::State);
    rig.bulk.read("o/r", &[5, 6], &options).await;
    rig.advance(30_000);
    let reply = rig.bulk.read("o/r", &[5, 6], &options).await;
    assert_eq!(sources(&reply), vec![(5, Source::Live), (6, Source::Cache)]);
}

#[tokio::test(start_paused = true)]
async fn a_pr_whose_local_head_moved_is_read_again() {
    let rig = rig_with(
        world(vec![pr_node(5, "OPEN", "SUCCESS", SHA)], 4000),
        GhBulkPolicy::default(),
    );
    rig.bulk
        .read("o/r", &[5], &ReadOptions::new(Need::State))
        .await;
    let mut options = ReadOptions::new(Need::State);
    options
        .heads
        .insert(5, "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2".into());
    let reply = rig.bulk.read("o/r", &[5], &options).await;
    assert_eq!(sources(&reply), vec![(5, Source::Live)]);
}

#[tokio::test(start_paused = true)]
async fn a_missing_number_is_remembered_for_a_minute() {
    let rig = rig_with(world(vec![], 4000), GhBulkPolicy::default());
    let options = ReadOptions::new(Need::Meta);
    let first = rig.bulk.read("o/r", &[9], &options).await;
    assert_eq!(first.items[&9].item, None);
    rig.advance(59_000);
    rig.bulk.read("o/r", &[9], &options).await;
    assert_eq!(rig.fake.count(), 1);
    rig.advance(2_000);
    rig.bulk.read("o/r", &[9], &options).await;
    assert_eq!(rig.fake.count(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_named_write_rereads_a_list_but_keeps_it_for_a_failed_read() {
    let rig = rig_with(world(vec![], 4000), GhBulkPolicy::default());
    let held = async || Ok(ListValue::Heads(Vec::new()));
    let failed = async || Err("down".to_owned().into());
    let first = rig.bulk.list("search:k", false, held).await.unwrap();
    let touched = rig.bulk.invalidate("o/r", &[5]);
    let after = rig.bulk.list("search:k", false, failed).await.unwrap();
    assert_eq!(
        (touched, first.error, after.error),
        (1, None, Some("down".to_owned()))
    );
}

#[tokio::test(start_paused = true)]
async fn a_failed_search_keeps_the_github_cause() {
    let rig = rig_with(
        |_, _| Err(GhError::RateLimited("slow down".into())),
        GhBulkPolicy::default(),
    );
    let request = GhRequest::Search {
        query: "is:pr".into(),
        limit: 5,
        fresh: false,
    };
    let err = run_gh_request(&rig.bulk, &request).await.unwrap_err();
    assert!(
        matches!(
            err,
            GhFailure::Read(ReadError::GitHub(GhError::RateLimited(_)))
        ),
        "{err:?}"
    );
    assert_eq!(err.to_string(), "slow down");
}

#[tokio::test(start_paused = true)]
async fn invalidating_marks_live_state_stale_but_meta_still_serves() {
    let rig = rig_with(
        world(
            vec![
                pr_node(5, "OPEN", "SUCCESS", SHA),
                pr_node(6, "MERGED", "SUCCESS", SHA),
            ],
            4000,
        ),
        GhBulkPolicy::default(),
    );
    rig.bulk
        .read("o/r", &[5, 6], &ReadOptions::new(Need::State))
        .await;
    assert_eq!(rig.bulk.invalidate("o/r", &[]), 1);
    let meta = rig
        .bulk
        .read("o/r", &[5], &ReadOptions::new(Need::Meta))
        .await;
    let state = rig
        .bulk
        .read("o/r", &[5, 6], &ReadOptions::new(Need::State))
        .await;
    assert_eq!(sources(&meta), vec![(5, Source::Cache)]);
    assert_eq!(sources(&state), vec![(5, Source::Live), (6, Source::Cache)]);
    assert_eq!(rig.bulk.invalidate("o/r", &[5, 6]), 2);
    assert_eq!(
        (rig.bulk.peek("o/r", 5), rig.bulk.peek("o/r", 6)),
        (None, None)
    );
    assert_eq!(rig.bulk.invalidate("other/repo", &[5]), 0);
}

#[tokio::test(start_paused = true)]
async fn a_rate_limit_pause_serves_what_is_held_and_reads_nothing() {
    let rig = rig_with(
        world(vec![issue_node(1, "OPEN")], 4000),
        GhBulkPolicy::default(),
    );
    let options = ReadOptions::new(Need::Meta);
    rig.bulk.read("o/r", &[1], &options).await;
    rig.advance(15 * 60_000);
    rig.gate
        .observe("API rate limit exceeded", RateBudget::GraphQl);
    let reply = rig.bulk.read("o/r", &[1, 2], &options).await;
    assert_eq!(sources(&reply), vec![(1, Source::Stale)]);
    assert!(
        reply
            .error
            .is_some_and(|message| message.contains("rate limit reached"))
    );
    assert_eq!(rig.fake.count(), 1);
    let fresh = ReadOptions {
        fresh: true,
        ..options
    };
    rig.bulk.read("o/r", &[1], &fresh).await;
    assert_eq!(rig.fake.count(), 2);
}

#[tokio::test(start_paused = true)]
async fn low_points_serve_stale_but_still_read_misses() {
    let rig = rig_with(
        world(vec![issue_node(1, "OPEN"), issue_node(2, "OPEN")], 10),
        GhBulkPolicy::default(),
    );
    let options = ReadOptions::new(Need::Meta);
    rig.bulk.read("o/r", &[1], &options).await;
    rig.advance(15 * 60_000);
    let reply = rig.bulk.read("o/r", &[1, 2], &options).await;
    assert_eq!(sources(&reply), vec![(1, Source::Stale), (2, Source::Live)]);
    assert!(
        reply
            .error
            .is_some_and(|message| message.contains("nearly spent"))
    );
    settle().await;
    assert_eq!(rig.fake.count(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_failed_read_says_why_and_caches_nothing() {
    let rig = rig_with(
        |_, _| Err(GhError::Transport("connection reset".into())),
        GhBulkPolicy::default(),
    );
    let reply = rig
        .bulk
        .read("o/r", &[1], &ReadOptions::new(Need::Meta))
        .await;
    assert_eq!(
        (reply.items.len(), reply.error),
        (0, Some("GitHub request failed: connection reset".into()))
    );
    assert_eq!(rig.bulk.peek("o/r", 1), None);
}

#[tokio::test(start_paused = true)]
async fn the_oldest_mutable_entry_is_evicted_first() {
    let nodes = vec![
        pr_node(1, "MERGED", "SUCCESS", SHA),
        issue_node(2, "OPEN"),
        issue_node(3, "OPEN"),
        issue_node(4, "OPEN"),
    ];
    let rig = rig_with(
        world(nodes, 4000),
        GhBulkPolicy {
            max_entries: 3,
            ..GhBulkPolicy::default()
        },
    );
    rig.bulk
        .read("o/r", &[1, 2, 3, 4], &ReadOptions::new(Need::Meta))
        .await;
    let held: Vec<bool> = (1..=4)
        .map(|number| rig.bulk.peek("o/r", number).is_some())
        .collect();
    assert_eq!(held, vec![true, false, true, true]);
}

async fn read(rig: &Rig, body: &str) -> (u16, Value) {
    handle_read(&rig.bulk, body).await
}

const fn held(item: Option<ob_forge::ForgeItem>, dirty: bool) -> Held {
    Held { item, at: 0, dirty }
}

#[rstest]
#[case::missing(None, false, Need::Meta, 60_000)]
#[case::open_issue_meta(Some(issue_node(1, "OPEN")), false, Need::Meta, 600_000)]
#[case::open_issue_state(Some(issue_node(1, "OPEN")), false, Need::State, 600_000)]
#[case::closed_issue(Some(issue_node(1, "CLOSED")), false, Need::State, u64::MAX)]
#[case::pending_pr(Some(pr_node(1, "OPEN", "PENDING", SHA)), false, Need::State, 20_000)]
#[case::settled_pr(Some(pr_node(1, "OPEN", "SUCCESS", SHA)), false, Need::State, 120_000)]
#[case::settled_pr_meta(Some(pr_node(1, "OPEN", "SUCCESS", SHA)), false, Need::Meta, 600_000)]
#[case::dirty_pr_state(Some(pr_node(1, "OPEN", "SUCCESS", SHA)), true, Need::State, 0)]
#[case::dirty_pr_meta(Some(pr_node(1, "OPEN", "SUCCESS", SHA)), true, Need::Meta, 600_000)]
#[case::merged_pr(
    Some(pr_node(1, "MERGED", "SUCCESS", SHA)),
    true,
    Need::State,
    u64::MAX
)]
fn ttls(#[case] node: Option<Value>, #[case] dirty: bool, #[case] need: Need, #[case] ttl: u64) {
    let item = node.map(|node| ob_provider_github_run::map_item(&node, "o/r").unwrap());
    assert_eq!(
        ttl_of(&held(item, dirty), need, &GhBulkPolicy::default()),
        ttl
    );
}

#[tokio::test(start_paused = true)]
async fn list_reads_are_cached_and_fresh_ones_are_not() {
    let rig = rig_with(
        |_, _| {
            Ok(
                json!({ "data": { "rateLimit": { "cost": 1, "remaining": 4000, "resetAt": "2099-01-01T00:00:00Z" },
                "repository": { "h0": { "nodes": [pr_node(7, "OPEN", "SUCCESS", SHA)] } } } }),
            )
        },
        GhBulkPolicy::default(),
    );
    let req = |fresh| GhRequest::Heads {
        repo: "o/r".into(),
        heads: vec!["b7".into()],
        state: "open".into(),
        limit: 30,
        fresh,
    };
    let first = run_gh_request(&rig.bulk, &req(false)).await.unwrap();
    rig.advance(10_000);
    let second = run_gh_request(&rig.bulk, &req(false)).await.unwrap();
    assert_eq!(
        (first.age_ms, second.age_ms, rig.fake.count()),
        (Some(0), Some(10_000), 1)
    );
    run_gh_request(&rig.bulk, &req(true)).await.unwrap();
    assert_eq!(rig.fake.count(), 2);
    // what a list returned is a full item: a later single read is a hit
    let one = rig
        .bulk
        .read("o/r", &[7], &ReadOptions::new(Need::State))
        .await;
    assert_eq!(
        (sources(&one), rig.fake.count()),
        (vec![(7, Source::Cache)], 2)
    );
}

fn heads_reply() -> Value {
    json!({ "data": { "rateLimit": { "cost": 1, "remaining": 4000, "resetAt": "2099-01-01T00:00:00Z" },
        "repository": { "h0": { "nodes": [pr_node(7, "OPEN", "SUCCESS", SHA)] } } } })
}

fn heads_of(repo: &str) -> GhRequest {
    GhRequest::Heads {
        repo: repo.into(),
        heads: vec!["b7".into()],
        state: "open".into(),
        limit: 30,
        fresh: false,
    }
}

#[tokio::test(start_paused = true)]
async fn list_reads_started_together_share_one_query() {
    let rig = rig_with(|_, _| Ok(heads_reply()), GhBulkPolicy::default());
    let req = heads_of("o/r");

    let (first, second) = tokio::join!(
        run_gh_request(&rig.bulk, &req),
        run_gh_request(&rig.bulk, &req)
    );

    assert_eq!(first.unwrap(), second.unwrap());
    assert_eq!(rig.fake.count(), 1);
}

#[rstest]
#[case::its_repo("o/r", 2)]
#[case::its_repo_in_another_case("O/R", 2)]
#[case::another_repo("o/other", 1)]
#[tokio::test(start_paused = true)]
async fn a_write_makes_the_lists_of_its_repo_read_again(#[case] wrote: &str, #[case] calls: usize) {
    let rig = rig_with(|_, _| Ok(heads_reply()), GhBulkPolicy::default());
    let req = heads_of("o/r");
    run_gh_request(&rig.bulk, &req).await.unwrap();

    let _touched: usize = rig.bulk.invalidate(wrote, &[7]);
    run_gh_request(&rig.bulk, &req).await.unwrap();

    assert_eq!(rig.fake.count(), calls);
}

#[tokio::test(start_paused = true)]
async fn a_light_read_is_cached_and_never_answers_a_full_one() {
    let rig = rig_with(
        |_, _| {
            Ok(
                json!({ "data": { "rateLimit": { "cost": 1, "remaining": 4000, "resetAt": "2099-01-01T00:00:00Z" },
                "repository": { "i7": { "__typename": "PullRequest", "number": 7, "state": "OPEN" } } } }),
            )
        },
        GhBulkPolicy::default(),
    );
    let body = r#"{"op":"light","repo":"o/r","numbers":[7],"branches":[],"fresh":false}"#;

    let first = read(&rig, body).await;
    let second = read(&rig, body).await;

    assert_eq!(
        (first.0, &second.1["light"]["i7"]["state"], rig.fake.count()),
        (200, &json!("OPEN"), 1)
    );
    assert_eq!(rig.bulk.peek("o/r", 7), None);
}

#[tokio::test(start_paused = true)]
async fn a_live_light_read_makes_older_batches_of_its_repo_read_again() {
    let rig = rig_with(
        |_, _| Ok(json!({ "data": { "repository": {} } })),
        GhBulkPolicy::default(),
    );
    let batch = r#"{"op":"light","repo":"o/r","numbers":[4,5],"branches":[],"fresh":false}"#;
    let live = r#"{"op":"light","repo":"O/R","numbers":[4],"branches":[],"fresh":true}"#;

    for body in [batch, live, batch] {
        read(&rig, body).await;
    }

    assert_eq!(rig.fake.count(), 3);
}

#[tokio::test(start_paused = true)]
async fn a_write_to_any_repo_makes_the_daemons_own_query_read_again() {
    let rig = rig_with(|_, _| Ok(json!({ "data": {} })), GhBulkPolicy::default());
    let variables = json!({});
    let own = || {
        rig.bulk
            .raw("raw::q", ("query{}", &variables), false, |_| Ok(()))
    };
    own().await.unwrap();

    let _touched: usize = rig.bulk.invalidate("o/r", &[]);
    own().await.unwrap();

    assert_eq!(rig.fake.count(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_light_reply_with_a_failed_alias_is_not_kept() {
    let rig = rig_with(
        |_, _| {
            Ok(json!({ "data": { "repository": { "i7": null } },
                "errors": [{ "path": ["repository", "i7"], "message": "Something went wrong" }] }))
        },
        GhBulkPolicy::default(),
    );
    let body = r#"{"op":"light","repo":"o/r","numbers":[7],"branches":[],"fresh":false}"#;

    let first = read(&rig, body).await;
    let second = read(&rig, body).await;

    assert_eq!((first.0, second.0, rig.fake.count()), (500, 500, 2));
}

#[tokio::test(start_paused = true)]
async fn a_light_read_of_a_missing_repo_is_answered_as_not_found() {
    let rig = rig_with(
        |_, _| {
            Ok(json!({ "data": { "repository": null },
                "errors": [{ "type": "NOT_FOUND", "path": ["repository"], "message": "gone" }] }))
        },
        GhBulkPolicy::default(),
    );
    let body = r#"{"op":"light","repo":"o/r","numbers":[7],"branches":[],"fresh":false}"#;

    let answer = read(&rig, body).await;

    assert_eq!(answer, (500, json!({ "error": "repo not found: gone" })));
}

#[tokio::test(start_paused = true)]
async fn a_failed_list_refresh_serves_the_old_list_with_the_error() {
    let down = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&down);
    let rig = rig_with(
        move |_, _| {
            if flag.load(Ordering::SeqCst) {
                Err(GhError::Transport("boom".into()))
            } else {
                Ok(
                    json!({ "data": { "search": { "issueCount": 7, "nodes": [issue_node(1, "OPEN")] } } }),
                )
            }
        },
        GhBulkPolicy::default(),
    );
    let req = |fresh| GhRequest::Search {
        query: "bug".into(),
        limit: 5,
        fresh,
    };
    let first = run_gh_request(&rig.bulk, &req(false)).await.unwrap();
    assert_eq!((first.total, first.error), (Some(7), None));
    down.store(true, Ordering::SeqCst);
    rig.advance(60_000);
    let served = run_gh_request(&rig.bulk, &req(true)).await.unwrap();
    assert_eq!(
        (served.total, served.age_ms, served.error),
        (
            Some(7),
            Some(60_000),
            Some("GitHub request failed: boom".into())
        )
    );
    rig.gate
        .observe("API rate limit exceeded", RateBudget::GraphQl);
    let paused = run_gh_request(&rig.bulk, &req(false)).await.unwrap();
    assert!(
        paused
            .error
            .is_some_and(|message| message.contains("rate limit reached"))
    );
    run_gh_request(
        &rig.bulk,
        &GhRequest::Search {
            query: "other".into(),
            limit: 5,
            fresh: false,
        },
    )
    .await
    .unwrap_err();
}

#[tokio::test(start_paused = true)]
async fn handlers_answer_400_for_bad_requests_and_count_invalidations() {
    let rig = rig_with(
        world(vec![pr_node(5, "OPEN", "SUCCESS", SHA)], 4000),
        GhBulkPolicy::default(),
    );
    assert_eq!(
        read(&rig, "nope").await,
        (400, json!({ "error": "body must be a JSON request" }))
    );
    assert_eq!(
        read(
            &rig,
            r#"{"op":"items","repo":"x","numbers":[1],"need":"meta"}"#
        )
        .await,
        (400, json!({ "error": "repo must be owner/name" }))
    );
    assert_eq!(
        read(
            &rig,
            r#"{"op":"items","repo":"o/..","numbers":[1],"need":"meta"}"#
        )
        .await,
        (400, json!({ "error": "repo must be owner/name" }))
    );
    assert_eq!(
        read(
            &rig,
            r#"{"op":"items","repo":"o/r","numbers":[],"need":"meta"}"#
        )
        .await,
        (
            400,
            json!({ "error": "numbers must be 1 to 200 positive integers" })
        )
    );
    assert_eq!(
        read(
            &rig,
            r#"{"op":"heads","repo":"o/r","heads":["a"],"state":"bogus","limit":3}"#
        )
        .await,
        (
            400,
            json!({ "error": "state must be open, closed, merged or all" })
        )
    );
    assert_eq!(
        read(
            &rig,
            r#"{"op":"heads","repo":"o/r","heads":["fix/#12"],"state":"open","limit":3}"#
        )
        .await,
        (
            400,
            json!({ "error": "branch name \"fix/#12\" has characters a query cannot carry" })
        )
    );
    assert_eq!(
        read(&rig, r#"{"op":"search","query":"  ","limit":3}"#).await,
        (
            400,
            json!({ "error": "query must be 1 to 1000 characters" })
        )
    );
    let (status, body) = read(
        &rig,
        r#"{"op":"items","repo":"o/r","numbers":[5],"need":"state"}"#,
    )
    .await;
    assert_eq!(
        (
            status,
            body["items"]["5"]["source"].clone(),
            body["items"]["5"]["item"]["number"].clone()
        ),
        (200, json!("live"), json!(5))
    );

    let scope = parse_invalidation(None, Some("ws1"), Some("5,x,-2,0")).unwrap();
    let repos = |ws: &str| {
        if ws == "ws1" {
            vec!["o/r".to_owned(), "o/other".to_owned()]
        } else {
            vec![]
        }
    };
    assert_eq!(
        handle_invalidate(&rig.bulk, &scope, repos),
        json!({ "touched": 1 })
    );
    assert_eq!(
        parse_invalidation(Some("bad"), None, None).map_err(String::from),
        Err("repo must be owner/name".into())
    );
    assert_eq!(
        parse_invalidation(None, Some("a b"), None).map_err(String::from),
        Err("ws is not a workspace name".into())
    );
}
