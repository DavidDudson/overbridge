use ob_proto::gui::{Frees, WorkRow};
use ob_worklist::frees;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn row(id: &str, status: &str, blocked_by: &[&str]) -> Value {
    json!({
        "repo": "app", "id": id, "title": id, "url": id, "status": status,
        "labels": [], "blockedBy": blocked_by, "updatedAt": "",
    })
}

#[test]
fn frees_counts_open_rows_behind_each_blocker_once() {
    let rows: Vec<WorkRow> = serde_json::from_value(json!([
        row("1", "todo", &[]),
        row("2", "todo", &["app#1"]),
        row("3", "todo", &["app#2", "app#1"]),
        row("4", "todo", &["app#3"]),
        row("5", "done", &["app#1"]),
        row("6", "todo", &["app#5"]),
        row("7", "todo", &["app#8"]),
        row("8", "todo", &["app#7"]),
    ]))
    .unwrap();
    let mut found: Vec<(String, usize, usize)> = frees(&rows)
        .into_iter()
        .map(|(key, Frees { direct, total })| (key, direct, total))
        .collect();

    found.sort();

    let want = [
        ("app#1", 2, 3),
        ("app#2", 1, 2),
        ("app#3", 1, 1),
        ("app#7", 1, 1),
        ("app#8", 1, 1),
    ];

    assert_eq!(
        found,
        want.map(|(key, direct, total)| (key.to_owned(), direct, total))
    );
}
