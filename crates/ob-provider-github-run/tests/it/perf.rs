//! Warm-read store latency, printed for the PR's before/after table; ignored by default as it reads the wall clock:
//! `cargo test -p ob-provider-github-run --release --test perf -- --ignored --nocapture`.

use std::time::Instant;

use crate::common::{issue_node, pr_node, rig_with, world};
use ob_forge::{GhRequest, Need};
use ob_provider_github_run::{GhBulkPolicy, ReadOptions, handle_read, run_gh_request};

fn percentile(sorted: &[u128], percent: usize) -> u128 {
    sorted
        .get(
            sorted
                .len()
                .saturating_sub(1)
                .saturating_mul(percent)
                .checked_div(100)
                .unwrap_or_default(),
        )
        .copied()
        .unwrap_or_default()
}

#[tokio::test]
#[ignore = "reads the wall clock; run by hand for the numbers"]
async fn warm_read_latency() {
    let mut nodes: Vec<serde_json::Value> =
        (1..=20).map(|number| issue_node(number, "OPEN")).collect();
    nodes.extend((21..=40).map(|node| {
        pr_node(
            node,
            "OPEN",
            "SUCCESS",
            "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1",
        )
    }));
    let rig = rig_with(world(nodes, 4000), GhBulkPolicy::default());
    let all: Vec<u64> = (1..=40).collect();
    rig.bulk
        .read("o/r", &all, &ReadOptions::new(Need::Meta))
        .await;
    let five = [3, 12, 24, 31, 40];
    let body = r#"{"op":"items","repo":"o/r","numbers":[3,12,24,31,40],"need":"meta"}"#;

    let (mut store, mut handler) = (Vec::new(), Vec::new());
    for _ in 0..3000 {
        let start = Instant::now();
        let reply = rig
            .bulk
            .read("o/r", &five, &ReadOptions::new(Need::Meta))
            .await;
        store.push(start.elapsed().as_nanos());
        assert_eq!(reply.items.len(), 5);
        let start = Instant::now();
        let (status, _) = handle_read(&rig.bulk, body).await;
        handler.push(start.elapsed().as_nanos());
        assert_eq!(status, 200);
    }
    let req = GhRequest::Items {
        repo: "o/r".into(),
        numbers: five.to_vec(),
        need: Need::Meta,
        fresh: false,
        body: false,
        links: false,
        heads: std::collections::BTreeMap::default(),
    };
    run_gh_request(&rig.bulk, &req).await.unwrap();
    store.sort_unstable();
    handler.sort_unstable();
    println!(
        "warm store read of 5 items:        p50 {} us, p99 {} us",
        percentile(&store, 50) / 1000,
        percentile(&store, 99) / 1000
    );
    println!(
        "warm /gh/read (parse+read+render): p50 {} us, p99 {} us",
        percentile(&handler, 50) / 1000,
        percentile(&handler, 99) / 1000
    );
    assert_eq!(rig.fake.count(), 1, "every read after the first is a hit");
}

/// The server's warm `pr status` path: the stored bundle read from disk, judged fresh, turned into a status and printed.
#[test]
#[ignore = "reads the wall clock; run by hand for the numbers"]
fn warm_pr_status_latency() {
    let fixtures: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/pr-context.json")).unwrap();
    let case = fixtures["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["name"] == "bot threads")
        .unwrap();
    let bundle: ob_forge::PrContext = serde_json::from_value(case["bundle"].clone()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    ob_forge::write_stored(dir.path(), &bundle).unwrap();
    let gates = regress::Regex::with_flags("^gate", "i").unwrap();
    let spent = |_: &str| 0;
    let mut times = Vec::new();
    for _ in 0..3000 {
        let start = Instant::now();
        let held = ob_forge::read_stored(dir.path(), "o/r", 5).unwrap();
        assert!(ob_provider_github_run::is_fresh(
            &held,
            None,
            false,
            held.built_at + 1000
        ));
        let facts = ob_forge::StatusFacts {
            repo: "ob",
            gates: Some(&gates),
            reruns_spent: &spent,
            watch: ob_forge::WatchState::None,
            local_head: None,
            fresh: false,
            age_ms: 1000,
            note: None,
            bots: crate::bots::BOTS,
        };
        let out = serde_json::to_string(&ob_forge::status_of(&held, &facts)).unwrap();
        assert!(out.contains("resolve-feedback"));
        times.push(start.elapsed().as_nanos());
    }
    times.sort_unstable();
    println!(
        "warm pr status (read, fresh, status, print): p50 {} us, p99 {} us",
        percentile(&times, 50) / 1000,
        percentile(&times, 99) / 1000
    );
}
