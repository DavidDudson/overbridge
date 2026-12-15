//! GraphQL points per hour of the PR list refresh over one simulated day, Rust path (obd's `LiveDeps` and `PrListService` over a
//! scripted GitHub). The TypeScript twin is `bun tools/bench-prlist-points.ts`; both print one JSON line. Run:
//! `cargo run --release -p obd --example prlist_points`.
#![allow(
    clippy::print_stdout,
    clippy::unwrap_used,
    reason = "a bench prints its result and panics on a broken fixture"
)]

#[path = "../tests/points/mod.rs"]
mod points;

#[tokio::main]
async fn main() {
    println!("{}", points::replay().await.json());
}
