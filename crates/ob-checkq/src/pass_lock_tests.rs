use std::path::Path;

use crate::config::Cache;
use crate::pass::{self, Entry, Failure, Pass, read_failures, read_passes, store_lock};

fn entry(name: &str) -> Entry<'_> {
    Entry {
        repo: "app",
        command: name,
        dir: "",
    }
}

fn record_both(meta: &Path, name: &str) {
    let ran = Pass {
        tree: "t".to_owned(),
        at_ms: 1.0,
    };
    let failed = Failure {
        tree: "t".to_owned(),
        at_ms: 1.0,
        exit: 1,
        tail: "boom".to_owned(),
    };

    pass::record_success(meta, entry(name), ran, &Cache::default());
    pass::record_failure(meta, entry(name), Some(failed), &Cache::default());
}

#[test]
fn passes_recorded_at_once_lose_no_entry() {
    let meta = tempfile::tempdir().unwrap();
    let names: Vec<String> = (0..8).map(|num| format!("cmd{num}")).collect();

    std::thread::scope(|scope| {
        for name in &names {
            let dir = meta.path();

            scope.spawn(move || record_both(dir, name));
        }
    });

    let passes = read_passes(meta.path());
    let failures = read_failures(meta.path());

    assert_eq!(
        (
            passes.len(),
            failures.len(),
            store_lock(meta.path()).exists()
        ),
        (8, 8, false)
    );
}
