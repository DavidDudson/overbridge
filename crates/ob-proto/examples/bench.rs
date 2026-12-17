//! Parse and write back a 500-workspace `state.json`, typed: `cargo run --release -p ob-proto --example bench`.
//! The TypeScript side is `bun crates/ob-proto/examples/bench.ts`; both build the same input from the full fixture.

#![allow(
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    reason = "a bench reports to stdout and stops on a bad fixture"
)]
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a benchmark: it reads a fixture and times itself"
)]

use std::time::Instant;

use ob_proto::Doc;
use ob_proto::state::State;

const WORKSPACES: usize = 500;
const ROUNDS: usize = 200;

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../proto/fixtures/state/full.json");
    let full: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root).unwrap()).unwrap();
    let mut state = full;
    let seed = state["workspaces"]["ENG-1"].clone();
    let workspaces = state["workspaces"].as_object_mut().unwrap();
    for index in 0..WORKSPACES {
        workspaces.insert(format!("ws-{index}"), seed.clone());
    }
    let text = serde_json::to_string_pretty(&state).unwrap();

    let start = Instant::now();
    let mut bytes = 0;
    for _ in 0..ROUNDS {
        let doc: Doc<State> = Doc::parse(&text).unwrap();
        bytes = doc.to_string_pretty().unwrap().len();
        assert_eq!(bytes, text.len(), "write back keeps the size");
    }
    let ms = start.elapsed().as_secs_f64() * 1000.0
        / f64::from(u32::try_from(ROUNDS).unwrap_or(u32::MAX));
    println!("rust typed parse + write back: {ms:.2} ms for {bytes} bytes");
}
