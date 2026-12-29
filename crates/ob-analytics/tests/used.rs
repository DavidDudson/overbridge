use std::fs;

use ob_analytics::{Source, Store, Used, path};
use pretty_assertions::assert_eq;
use rstest::rstest;

fn click(id: &str, screen: &str, input: &str, at: u64) -> String {
    format!("{{\"at\":{at},\"id\":\"{id}\",\"screen\":\"{screen}\",\"input\":\"{input}\"}}\n")
}

fn used(id: &str, screen: &str, count: i64, last_ms: i64) -> Used {
    Used {
        id: id.to_owned(),
        screen: screen.to_owned(),
        count,
        last_ms,
    }
}

#[rstest]
#[case::ever(None, [used("a", "fleet", 2, 200_000), used("a", "work", 1, 900_000), used("b", "fleet", 1, 100_000)])]
#[case::since(Some(200), [used("a", "fleet", 1, 200_000), used("a", "work", 1, 900_000), used("b", "fleet", 0, 100_000)])]
#[case::after_every_click(Some(901), [used("a", "fleet", 0, 200_000), used("a", "work", 0, 900_000), used("b", "fleet", 0, 100_000)])]
fn counts_follow_the_window_and_last_use_does_not(
    #[case] since: Option<i64>,
    #[case] want: [Used; 3],
) {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("clicks.jsonl");
    let lines = [
        click("b", "fleet", "mouse", 100_000),
        click("a", "fleet", "keyboard", 199_000),
        click("a", "fleet", "mouse", 200_000),
        click("a", "work", "mouse", 900_000),
    ];
    fs::write(&log, lines.concat()).unwrap();
    let mut store = Store::open(&path(dir.path())).unwrap();
    store.ingest(&Source::Clicks, &log).unwrap();

    assert_eq!(store.used(since).unwrap(), want);
}
