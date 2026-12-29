use ob_prs_cmd::{PrRow, WatchMark, WatchStep, watch_key_step};
use pretty_assertions::assert_eq;
use serde_json::json;

fn row(extra: &serde_json::Value) -> PrRow {
    let mut base = json!({ "repo": "o/r", "number": 1, "url": "https://github.com/o/r/pull/1" });

    if let (Some(into), Some(from)) = (base.as_object_mut(), extra.as_object()) {
        into.extend(from.clone());
    }

    serde_json::from_value(base).unwrap_or_default()
}

#[test]
fn w_toggles_any_open_row_and_w_wakes_only_a_watched_one() {
    let watched = row(&json!({}));
    let run = |verb: &str, progress: &str| {
        Some(WatchStep::Run {
            args: vec!["watch".to_owned(), verb.to_owned(), "o/r#1".to_owned()],
            progress: progress.to_owned(),
        })
    };

    assert_eq!(
        watch_key_step("w", Some(&watched), None),
        run("toggle", "toggling watch on")
    );
    assert_eq!(
        watch_key_step("W", Some(&watched), Some(WatchMark::Watching)),
        run("wake", "waking the workspace of")
    );
    assert_eq!(
        watch_key_step("W", Some(&watched), None),
        Some(WatchStep::Message(
            "o/r#1 is not watched, so it has no workspace to wake".to_owned()
        ))
    );
    assert_eq!(
        watch_key_step(
            "W",
            Some(&row(&json!({"merged": true}))),
            Some(WatchMark::Watching)
        ),
        None
    );
    assert_eq!(
        watch_key_step("x", Some(&watched), Some(WatchMark::Watching)),
        None
    );
}
