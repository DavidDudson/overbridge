//! TypeScript and Rust write the same state file and jsonl log at once; nothing may be lost or torn.

use std::error::Error;
use std::path::Path;
use std::process::Command;
use std::thread;

use ob_fs::{LockPolicy, MetaDir, SystemPace, append, read, update_json};
use serde_json::{Value, json};

type Failure = Box<dyn Error + Send + Sync>;

const WRITES: u32 = 10_000;

/// Adds one to the `hammer.rs` counter of the state file.
fn bump_hammer(state: &mut Value) {
    let Some(root) = state.as_object_mut() else {
        return;
    };
    let hammer = root.entry("hammer").or_insert_with(|| json!({}));
    let seen = hammer.get("rs").and_then(Value::as_u64).unwrap_or(0);
    if let Some(counts) = hammer.as_object_mut() {
        counts.insert("rs".to_owned(), json!(seen.saturating_add(1)));
    }
}

/// Rust's share of the work: `WRITES` locked counter updates and `WRITES` appended lines.
fn rust_writer(meta: &MetaDir) -> Result<(), Failure> {
    let log = meta.as_ref().join("hammer.jsonl");
    for index in 0..WRITES {
        update_json(
            &meta.state_file(),
            (&meta.state_lock(), LockPolicy::default()),
            &SystemPace,
            || json!({"version": 1, "workspaces": {}}),
            |state: &mut Value| {
                bump_hammer(state);
                Ok::<(), std::convert::Infallible>(())
            },
        )?;
        append(&log, &[json!({"w": "rs", "i": index})])?;
    }
    Ok(())
}

fn repo_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap_or_else(|| Path::new("."))
}

#[test]
fn ten_thousand_writes_each_from_typescript_and_rust_lose_and_tear_nothing() -> Result<(), Failure>
{
    if std::env::var("OB_FS_INTEROP").is_ok_and(|value| value == "skip") {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let root = std::fs::canonicalize(dir.path())?;
    let meta = MetaDir::open(&root)?;
    std::fs::create_dir_all(meta.as_ref())?;

    let mut bun = Command::new("bun")
        .arg("tools/fs-hammer.ts")
        .arg(WRITES.to_string())
        .current_dir(repo_root())
        .env("OVERBRIDGE_ROOT", &root)
        .spawn()
        .map_err(|err| {
            format!("bun is required for this test (set OB_FS_INTEROP=skip to skip): {err}")
        })?;
    let rust = thread::scope(|scope| scope.spawn(|| rust_writer(&meta)).join());
    let status = bun.wait()?;

    assert!(status.success(), "bun hammer exited with {status}");
    rust.ok().ok_or("rust writer panicked")??;

    let state: Value = serde_json::from_slice(&std::fs::read(meta.state_file())?)?;
    assert_eq!(state["hammer"]["ts"], json!(WRITES), "typescript counter");
    assert_eq!(state["hammer"]["rs"], json!(WRITES), "rust counter");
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
    let want: Vec<(String, u64)> = ["rs", "ts"]
        .iter()
        .flat_map(|writer| (0..u64::from(WRITES)).map(move |seq| ((*writer).to_owned(), seq)))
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
