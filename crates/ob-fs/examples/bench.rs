//! The "after" numbers: the same three jobs as `tools/fs-bench.ts`, through ob-fs.
//! Usage: `cargo run --release -p ob-fs --example bench -- [updates] [appends] [reads]`

use std::error::Error;
use std::io::Write as _;
use std::time::Instant;

use ob_fs::{LockPolicy, MetaDir, ReadCache, SystemPace, append, update_json};
use serde_json::{Value, json};

fn arg(index: usize, default: u32) -> u32 {
    std::env::args()
        .nth(index)
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn millis(since: Instant) -> f64 {
    (since.elapsed().as_secs_f64() * 10_000.0).round() / 10.0
}

fn main() -> Result<(), Box<dyn Error>> {
    let (updates, appends, reads) = (arg(1, 10_000), arg(2, 10_000), arg(3, 100_000));
    let dir = tempfile::tempdir()?;
    let meta = MetaDir::open(dir.path())?;

    let start = Instant::now();
    for _ in 0..updates {
        update_json(
            &meta.state_file(),
            &meta.state_lock(),
            LockPolicy::default(),
            &SystemPace,
            || json!({"version": 1, "workspaces": {}}),
            |_state: &mut Value| Ok::<(), std::convert::Infallible>(()),
        )?;
    }
    let locked_updates = millis(start);

    let log = dir.path().join("bench.jsonl");
    let start = Instant::now();
    for seq in 0..appends {
        append(&log, &[json!({"w": "rs", "i": seq})])?;
    }
    let appends_ms = millis(start);

    let cached = dir.path().join("cached.json");
    std::fs::write(&cached, r#"{"at":1}"#)?;
    let mut cache = ReadCache::new(|text: &str| serde_json::from_str::<Value>(text).ok());
    let start = Instant::now();
    for _ in 0..reads {
        cache.read(&cached);
    }
    let cached_reads = millis(start);

    writeln!(
        std::io::stdout(),
        "{}",
        json!({"lang": "rs", "updates": updates, "appends": appends, "reads": reads,
               "lockedUpdatesMs": locked_updates, "appendsMs": appends_ms, "cachedReadsMs": cached_reads})
    )?;
    Ok(())
}
