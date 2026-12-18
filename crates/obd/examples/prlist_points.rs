//! GraphQL points per hour of the PR list refresh over one simulated day, Rust path (obd's `LiveDeps` and `PrListService` over a
//! scripted GitHub). The TypeScript twin is `bun tools/bench-prlist-points.ts`; both print one JSON line. Run:
//! `cargo run --release -p obd --example prlist_points`.
#[path = "../tests/points/mod.rs"]
mod points;

use std::io::Write as _;

use num_traits::ToPrimitive as _;
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), points::Failure> {
    let day = points::replay().await?;
    let points = day.points.to_f64().ok_or("points are not a float")?;
    let hours = day.per_hour.len().to_f64().ok_or("hours are not a float")?;
    let line = json!({ "path": "rust", "points": day.points, "pointsPerHour": points / hours, "calls": day.calls, "cost": day.cost });
    writeln!(std::io::stdout().lock(), "{line}")?;
    Ok(())
}
