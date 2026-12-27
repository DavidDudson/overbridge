//! `check-defer`: commands that wait until every implementation task of the workspace is started.

use ob_proto::state::{Task, TaskKind};

/// The first task still to start, when `argv` begins with the words of a `check-defer` entry.
pub(super) fn deferred<'a>(
    defer: &[String],
    argv: &[String],
    tasks: &'a [Task],
) -> Option<&'a Task> {
    let listed = defer.iter().any(|entry| {
        let words = entry.split_whitespace().count();

        words > 0
            && argv
                .get(..words)
                .is_some_and(|head| head.iter().map(String::as_str).eq(entry.split_whitespace()))
    });

    ob_task::open(tasks)
        .into_iter()
        .find(|task| listed && task.kind == TaskKind::Impl && task.started_at.is_none())
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::a_step_is_still_to_start("cargo clippy -p a", "impl", None, Some(1))]
    #[case::the_last_step_is_under_way("cargo clippy -p a", "impl", Some("now"), None)]
    #[case::tests_are_not_listed("cargo test -p a", "impl", None, None)]
    #[case::a_word_is_not_a_prefix("cargo clippy-driver", "impl", None, None)]
    #[case::criteria_do_not_count("cargo clippy", "ac", None, None)]
    fn a_listed_command_waits_for_the_unstarted_steps(
        #[case] command: &str,
        #[case] kind: &str,
        #[case] started: Option<&str>,
        #[case] want: Option<u64>,
    ) {
        let tasks: Vec<Task> = serde_json::from_value(json!([
            {"id": 1, "title": "step", "kind": kind, "created": "then", "startedAt": started}
        ]))
        .expect("tasks");
        let argv: Vec<String> = command.split(' ').map(str::to_owned).collect();
        let found = deferred(&["cargo clippy".to_owned()], &argv, &tasks);

        assert_eq!(found.map(|task| task.id), want);
    }
}
