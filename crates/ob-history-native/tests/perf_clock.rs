//! The stamp on `perf.json`.

use pretty_assertions::assert_eq;
use serde_json::{Value, json};

#[test]
fn the_perf_views_are_stamped_when_the_fold_ends() {
    let root = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let meta = root.path().join(".overbridge");
    std::fs::create_dir_all(&meta).unwrap_or_else(|err| panic!("{err}"));
    let ticks = std::cell::Cell::new(0.0);
    let clock = || {
        ticks.set(ticks.get() + 1000.0);
        ticks.get()
    };

    let text = ob_history_native::fold_perf_clocked(
        &meta,
        &ob_history::store::Files(&meta),
        &|_| None,
        &clock,
        ob_provider_all::PROVIDERS.vocabulary(),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let views: Value = serde_json::from_str(&text).unwrap_or_else(|err| panic!("{err}"));

    assert_eq!(views["at"], json!(2000));
}
