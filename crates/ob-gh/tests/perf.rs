//! Warm-read latency of the store, printed for the PR's before/after table. Run:
//! `cargo test -p ob-gh --release --test perf -- --ignored --nocapture`. Ignored by default: it reads the wall clock.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test code: a panic is the failure"
)]

mod common;

use std::time::Instant;

use common::{issue_node, pr_node, rig_with, world};
use ob_gh::{GhBulkPolicy, GhRequest, Need, ReadOptions, handle_read, run_gh_request};

fn percentile(sorted: &[u128], p: usize) -> u128 {
    sorted[(sorted.len() - 1) * p / 100]
}

#[tokio::test]
#[ignore = "reads the wall clock; run by hand for the numbers"]
async fn warm_read_latency() {
    let mut nodes: Vec<serde_json::Value> = (1..=20).map(|n| issue_node(n, "OPEN")).collect();
    nodes.extend((21..=40).map(|n| {
        pr_node(
            n,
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
        let t = Instant::now();
        let r = rig
            .bulk
            .read("o/r", &five, &ReadOptions::new(Need::Meta))
            .await;
        store.push(t.elapsed().as_nanos());
        assert_eq!(r.items.len(), 5);
        let t = Instant::now();
        let (status, _) = handle_read(&rig.bulk, body).await;
        handler.push(t.elapsed().as_nanos());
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
