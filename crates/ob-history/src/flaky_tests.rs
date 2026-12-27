use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::{rows, to_json};
use crate::record::Record;

/// A check record of `command` on `tree`, ending at `at` after 100 ms.
fn run(at: u32, command: &str, tree: &str, exit: i32) -> Value {
    json!({
        "kind": "check", "at": at, "repo": "app", "command": command, "cls": "test",
        "queuedMs": 0, "runMs": 100, "exit": exit, "tree": tree,
    })
}

fn view(workspaces: &[(&str, Vec<Value>)]) -> Value {
    let all: Vec<(String, Vec<Record>)> = workspaces
        .iter()
        .map(|(ws, records)| {
            let records = records
                .iter()
                .map(|rec| serde_json::from_value(rec.clone()).unwrap())
                .collect();
            ((*ws).to_owned(), records)
        })
        .collect();
    to_json(&rows(&all, 0.0))
}

#[test]
fn a_run_after_a_failure_of_the_same_command_in_its_workspace_is_a_rerun() {
    let got = view(&[
        (
            "a",
            vec![
                run(1, "t", "x", 1),
                run(2, "u", "x", 0),
                run(3, "t", "y", 0),
                run(4, "t", "y", 0),
            ],
        ),
        ("b", vec![run(5, "t", "z", 0)]),
    ]);

    assert_eq!(
        got,
        json!({"reruns": 1, "rerunMs": 100, "commands": [
            {"repo": "app", "command": "t", "runs": 4, "reruns": 1, "rerunMs": 100, "flakyTrees": 0},
        ]})
    );
}

#[rstest::rstest]
#[case::failed(1, 1)]
#[case::gave_up(75, 0)]
#[case::timed_out(124, 0)]
#[case::not_executable(126, 0)]
#[case::not_found(127, 0)]
#[case::stalled(137, 0)]
#[case::interrupted(130, 0)]
fn only_a_run_with_a_verdict_makes_a_tree_flaky(#[case] exit: i32, #[case] trees: i32) {
    let got = view(&[
        ("a", vec![run(1, "t", "x", exit)]),
        ("b", vec![run(2, "t", "x", 0)]),
    ]);

    assert_eq!(
        got["commands"][0]["flakyTrees"].as_i64().unwrap_or(0),
        i64::from(trees)
    );
}

#[test]
fn a_pass_on_another_tree_is_not_flaky_and_a_killed_run_counts_for_nothing() {
    let mut killed = run(2, "t", "x", 1);
    killed["killed"] = json!(true);

    let got = view(&[("a", vec![run(1, "t", "x", 0), killed, run(3, "t", "y", 1)])]);

    assert_eq!(got, json!({"reruns": 0, "rerunMs": 0, "commands": []}));
}
