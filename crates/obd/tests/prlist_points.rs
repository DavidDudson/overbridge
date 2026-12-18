//! The PR list refresh over one simulated day: the Rust path costs no more GraphQL points than the TypeScript one on the same
//! script. Both literals live in `prlist-day.json` (`expected`); `test/bench-prlist-points.test.ts` pins the TypeScript one.
mod points;

use pretty_assertions::assert_eq;
use serde_json::json;

#[test]
fn the_cost_model_prices_the_recorded_queries() -> Result<(), points::Failure> {
    let recorded: serde_json::Value = serde_json::from_str(&points::fixture("prlist-read.json")?)?;
    let text = &recorded["text"];
    let detail = text["detailQuery"].as_str().ok_or("no detailQuery")?;
    let sizes = [1, 4, 10, 25]
        .iter()
        .map(|count| points::query_cost(detail, *count))
        .collect::<Result<Vec<u64>, _>>()?;
    let reviews = text["reviewQueries"]
        .as_array()
        .ok_or("no reviewQueries")?
        .iter()
        .map(|item| points::query_cost(item["expected"].as_str().ok_or("no expected query")?, 0))
        .collect::<Result<Vec<u64>, _>>()?;
    assert_eq!(
        points::query_cost(ob_gh::PROBE_QUERY, 0)?,
        1,
        "the probe costs one point"
    );
    assert_eq!(sizes, [1, 4, 11, 27], "detail query points by id count");
    assert_eq!(reviews, [1, 13, 53], "review query points");
    Ok(())
}

#[tokio::test]
async fn a_simulated_day_costs_the_rust_path_no_more_points_than_the_ts_path()
-> Result<(), points::Failure> {
    let day = points::replay().await?;
    let script = points::script()?;
    let want = &script["expected"];
    assert_eq!(
        json!({ "points": day.points, "calls": day.calls }),
        want["rust"],
        "the Rust path moved: re-run the example and the TS bench, then update expected"
    );
    assert!(
        want["rust"]["points"].as_u64() <= want["ts"]["points"].as_u64(),
        "the Rust path costs more points than the TS path"
    );
    Ok(())
}
