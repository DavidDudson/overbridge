//! Two writer threads update the same state file and jsonl log at once; nothing may be lost or torn.

use std::error::Error;
use std::thread;

use ob_fs::{LockPolicy, MetaDir, SystemPace, append, read, update_json};
use serde_json::{Value, json};

type Failure = Box<dyn Error + Send + Sync>;

const WRITES: u32 = 10_000;

/// Adds one to the writer's counter in the state file.
fn bump_counter(state: &mut Value, name: &str) {
    let Some(root) = state.as_object_mut() else {
        return;
    };
    let hammer = root.entry("hammer").or_insert_with(|| json!({}));
    let seen = hammer.get(name).and_then(Value::as_u64).unwrap_or(0);
    if let Some(counts) = hammer.as_object_mut() {
        counts.insert(name.to_owned(), json!(seen.saturating_add(1)));
    }
}

/// One writer's share of the work: `WRITES` locked counter updates and `WRITES` appended lines.
fn run_writer(meta: &MetaDir, name: &str) -> Result<(), Failure> {
    let log = meta.as_ref().join("hammer.jsonl");
    for index in 0..WRITES {
        update_json(
            &meta.state_file(),
            (&meta.state_lock(), LockPolicy::default()),
            &SystemPace,
            || json!({"version": 1, "workspaces": {}}),
            |state: &mut Value| {
                bump_counter(state, name);
                Ok::<(), std::convert::Infallible>(())
            },
        )?;
        append(&log, &[json!({"w": name, "i": index})])?;
    }
    Ok(())
}

#[test]
fn ten_thousand_writes_each_from_two_writers_lose_and_tear_nothing() -> Result<(), Failure> {
    let dir = tempfile::tempdir()?;
    let root = std::fs::canonicalize(dir.path())?;
    let meta = MetaDir::open(&root)?;
    std::fs::create_dir_all(meta.as_ref())?;

    let (first, second) = thread::scope(|scope| {
        let left = scope.spawn(|| run_writer(&meta, "a"));
        let right = scope.spawn(|| run_writer(&meta, "b"));
        (left.join(), right.join())
    });
    first.ok().ok_or("writer a panicked")??;
    second.ok().ok_or("writer b panicked")??;

    let state: Value = serde_json::from_slice(&std::fs::read(meta.state_file())?)?;
    assert_eq!(state["hammer"]["a"], json!(WRITES), "counter a");
    assert_eq!(state["hammer"]["b"], json!(WRITES), "counter b");
    assert_eq!(state["version"], json!(1), "state header survived");

    let log = meta.as_ref().join("hammer.jsonl");
    let raw = std::fs::read_to_string(&log)?;
    assert_eq!(
        raw.lines().count(),
        2 * usize::try_from(WRITES)?,
        "lines in the log"
    );
    let mut seen: Vec<(String, u64)> = read::<Value>(&log)?
        .map(|value| {
            (
                value["w"].as_str().unwrap_or("").to_owned(),
                value["i"].as_u64().unwrap_or(u64::MAX),
            )
        })
        .collect();
    assert_eq!(seen.len(), 2 * usize::try_from(WRITES)?, "lines that parse");
    seen.sort_unstable();
    let want: Vec<(String, u64)> = ["a", "b"]
        .iter()
        .flat_map(|name| (0..u64::from(WRITES)).map(move |seq| ((*name).to_owned(), seq)))
        .collect();
    assert_eq!(seen, want, "every write of both writers, once");

    let left: Vec<std::path::PathBuf> = std::fs::read_dir(meta.as_ref())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("tmp") || ext.eq_ignore_ascii_case("lock")
            })
        })
        .collect();
    assert!(left.is_empty(), "leftover files: {left:?}");
    Ok(())
}
