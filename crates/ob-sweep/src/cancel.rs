use serde_json::Value;

#[must_use]
pub fn superseded_runs(listed: &Value, merged_at: &str) -> Vec<u64> {
    listed
        .as_array()
        .into_iter()
        .flatten()
        .filter(|run| {
            run.get("status").and_then(Value::as_str) != Some("completed")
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
    #[case::running("in_progress", "2026-01-01T00:00:00Z", vec![7])]
    #[case::queued("queued", "2026-01-01T00:00:00Z", vec![7])]
    #[case::finished("completed", "2026-01-01T00:00:00Z", vec![])]
    #[case::started_by_the_merge("queued", "2026-01-02T00:00:00Z", vec![])]
    #[case::after_the_merge("queued", "2026-01-03T00:00:00Z", vec![])]
    fn only_unfinished_runs_older_than_the_merge(
        #[case] status: &str,
        #[case] created: &str,
        #[case] want: Vec<u64>,
    ) {
        let listed = json!([{ "databaseId": 7, "status": status, "createdAt": created }]);

        assert_eq!(superseded_runs(&listed, "2026-01-02T00:00:00Z"), want);
    }
}
