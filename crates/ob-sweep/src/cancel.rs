use serde_json::Value;

const PR_EVENTS: [&str; 3] = ["pull_request", "pull_request_target", "push"];

#[must_use]
pub fn superseded_runs(listed: &Value, merged_at: &str) -> Vec<u64> {
    listed
        .as_array()
        .into_iter()
        .flatten()
        .filter(|run| {
            run.get("status").and_then(Value::as_str) != Some("completed")
                && run
                    .get("event")
                    .and_then(Value::as_str)
                    .is_some_and(|event| PR_EVENTS.contains(&event))
                && run
                    .get("createdAt")
                    .and_then(Value::as_str)
                    .is_some_and(|at| at < merged_at)
        })
        .filter_map(|run| run.get("databaseId").and_then(Value::as_u64))
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::superseded_runs;

    #[rstest]
    #[case::running("pull_request", "in_progress", "2026-01-01T00:00:00Z", vec![7])]
    #[case::queued_push("push", "queued", "2026-01-01T00:00:00Z", vec![7])]
    #[case::privileged_pr("pull_request_target", "queued", "2026-01-01T00:00:00Z", vec![7])]
    #[case::manual_deploy("workflow_dispatch", "in_progress", "2026-01-01T00:00:00Z", vec![])]
    #[case::finished("pull_request", "completed", "2026-01-01T00:00:00Z", vec![])]
    #[case::started_by_the_merge("pull_request", "queued", "2026-01-02T00:00:00Z", vec![])]
    #[case::after_the_merge("pull_request", "queued", "2026-01-03T00:00:00Z", vec![])]
    fn only_unfinished_pr_runs_older_than_the_merge(
        #[case] event: &str,
        #[case] status: &str,
        #[case] created: &str,
        #[case] want: Vec<u64>,
    ) {
        let listed =
            json!([{ "databaseId": 7, "event": event, "status": status, "createdAt": created }]);

        assert_eq!(superseded_runs(&listed, "2026-01-02T00:00:00Z"), want);
    }
}
