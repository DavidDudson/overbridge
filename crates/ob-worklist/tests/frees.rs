use std::collections::HashMap;

use ob_proto::gui::{Frees, WorkRow};
use ob_worklist::{Wait, frees};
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
    let mut found: Vec<(String, usize, usize)> = frees(&rows, &[])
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

#[test]
fn frees_follows_chains_through_tickets_outside_the_list() {
    let rows: Vec<WorkRow> = serde_json::from_value(json!([
        row("1", "todo", &[]),
        row("2", "todo", &[]),
        row("3", "done", &[]),
    ]))
    .unwrap();
    let outside = [
        ("1", "far"),
        ("far", "further"),
        ("further", "2"),
        ("2", "3"),
        ("further", "1"),
    ]
    .map(|(blocker, blocked)| Wait {
        blocker: blocker.to_owned(),
        blocked: blocked.to_owned(),
    });

    let found = frees(&rows, &outside);

    assert_eq!(
        found,
        HashMap::from([(
            "app#1".to_owned(),
            Frees {
                direct: 1,
                total: 3
            }
        )])
    );
}

#[test]
fn frees_counts_edges_of_an_issue_joined_into_another_row() {
    let mut joined = row("1", "todo", &[]);
    joined["links"] = json!([{ "kind": "issue", "id": "app#5", "url": "five" }]);
    let rows: Vec<WorkRow> =
        serde_json::from_value(json!([joined, row("6", "todo", &[])])).unwrap();
    let outside = [("five", "far"), ("6", "five")].map(|(blocker, blocked)| Wait {
        blocker: blocker.to_owned(),
        blocked: blocked.to_owned(),
    });

    let found = frees(&rows, &outside);

    assert_eq!(
        found,
        HashMap::from([
            (
                "app#1".to_owned(),
                Frees {
                    direct: 1,
                    total: 1
                }
            ),
            (
                "app#6".to_owned(),
                Frees {
                    direct: 1,
                    total: 2
                }
            ),
        ])
    );
}

#[test]
fn frees_names_jira_tickets_by_key() {
    let mut listed = row("ENG-1", "todo", &[]);
    listed["url"] = json!("");
    let rows: Vec<WorkRow> = serde_json::from_value(json!([listed])).unwrap();
    let outside = [("ENG-1", "OPS-2"), ("OPS-2", "OPS-3")].map(|(blocker, blocked)| Wait {
        blocker: blocker.to_owned(),
        blocked: blocked.to_owned(),
    });

    let found = frees(&rows, &outside);

    assert_eq!(
        found,
        HashMap::from([(
            "ENG-1".to_owned(),
            Frees {
                direct: 1,
                total: 2
            }
        )])
    );
}
