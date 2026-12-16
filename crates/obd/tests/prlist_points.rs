//! The PR list refresh over one simulated day: the Rust path costs no more GraphQL points than the TypeScript one on the same
//! script. Both literals live in `prlist-day.json` (`expected`); `test/bench-prlist-points.test.ts` pins the TypeScript one.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::missing_assert_message,
    reason = "test code: a panic is the failure"
)]

mod points;

use pretty_assertions::assert_eq;
use serde_json::json;

#[test]
fn the_cost_model_prices_the_recorded_queries() {
    let recorded: serde_json::Value =
        serde_json::from_str(&points::fixture("prlist-read.json")).unwrap();
    let text = &recorded["text"];
    let detail = text["detailQuery"].as_str().unwrap();
    let sizes: Vec<u64> = [1, 4, 10, 25]
        .iter()
        .map(|count| points::query_cost(detail, *count))
        .collect();
    let reviews: Vec<u64> = text["reviewQueries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| points::query_cost(item["expected"].as_str().unwrap(), 0))
        .collect();
    assert_eq!(points::query_cost(ob_gh::PROBE_QUERY, 0), 1);
    assert_eq!(sizes, [1, 4, 11, 27]);
    assert_eq!(reviews, [1, 13, 53]);
}

#[tokio::test]
async fn a_simulated_day_costs_the_rust_path_no_more_points_than_the_ts_path() {
    let day = points::replay().await;
    let want = &points::script()["expected"];
    assert_eq!(
        json!({ "points": day.points, "calls": day.calls }),
        want["rust"],
        "the Rust path moved: re-run the example and the TS bench, then update expected"
    );
    assert!(want["rust"]["points"].as_u64() <= want["ts"]["points"].as_u64());
}
