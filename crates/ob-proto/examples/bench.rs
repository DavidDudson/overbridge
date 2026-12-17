//! Parse and write back a 500-workspace `state.json`, typed: `cargo run --release -p ob-proto --example bench`.
//! The TypeScript side is `bun crates/ob-proto/examples/bench.ts`; both build the same input from the full fixture.

#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a benchmark: it reads a fixture and times itself"
)]

use std::error::Error;
use std::io::{self, Write as _};
use std::time::Instant;

use ob_proto::Doc;
use ob_proto::state::State;

const WORKSPACES: usize = 500;
const ROUNDS: u32 = 200;

fn main() -> Result<(), Box<dyn Error>> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../proto/fixtures/state/full.json");
    let full: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root)?)?;
    let mut state = full;
    let workspaces = state
        .get_mut("workspaces")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("the fixture has no workspaces object")?;
    let seed = workspaces
        .get("ENG-1")
        .ok_or("the fixture has no ENG-1 workspace")?
        .clone();
    for index in 0..WORKSPACES {
        workspaces.insert(format!("ws-{index}"), seed.clone());
    }
    let text = serde_json::to_string_pretty(&state)?;

    let start = Instant::now();
    let mut bytes = 0;
    for _ in 0..ROUNDS {
        let doc: Doc<State> = Doc::parse(&text)?;
        bytes = doc.to_string_pretty()?.len();
        assert_eq!(bytes, text.len(), "write back keeps the size");
    }
    let ms = start.elapsed().as_secs_f64() * 1000.0 / f64::from(ROUNDS);
    writeln!(
        io::stdout(),
        "rust typed parse + write back: {ms:.2} ms for {bytes} bytes"
    )?;
    Ok(())
}
