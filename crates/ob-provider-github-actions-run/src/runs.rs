//! Actions run links, and the `gh` words that list and rerun runs.

use std::sync::LazyLock;

use ob_forge::RunIds;
use regex::Regex;
use serde_json::Value;

static RUN_LINK: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"/actions/runs/(\d+)(?:/jobs?/(\d+))?").ok());

/// The ids in `link` (`…/actions/runs/<run>/job/<job>`); none for any other link.
pub(crate) fn ids(link: &str) -> Option<RunIds> {
    let caps = RUN_LINK.as_ref()?.captures(link)?;

    Some(RunIds {
        run: caps.get(1)?.as_str().to_owned(),
        job: caps.get(2).map(|matched| matched.as_str().to_owned()),
    })
}

pub(crate) fn rerun(ids: &RunIds) -> Vec<String> {
    let words = ids.job.as_deref().map_or_else(
        || vec!["run", "rerun", &ids.run, "--failed"],
        |job| vec!["run", "rerun", "--job", job],
    );

    words.into_iter().map(str::to_owned).collect()
}

pub(crate) fn commit_runs(slug: &str, sha: &str) -> Vec<String> {
    [
        "run",
        "list",
        "-R",
        slug,
        "--commit",
        sha,
        "--json",
        "databaseId,conclusion",
        "--limit",
        "30",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// The ids of the failed runs in `gh run list`'s reply; none when it is not a list of objects.
pub(crate) fn failed_runs(reply: &str) -> Option<Vec<String>> {
    let Value::Array(runs) = serde_json::from_str::<Value>(reply).ok()? else {
        return None;
    };

    if runs.iter().any(Value::is_null) {
        return None;
    }

    Some(
        runs.iter()
            .filter(|run| {
                matches!(
                    run.get("conclusion").and_then(Value::as_str),
                    Some("failure" | "timed_out" | "startup_failure")
                )
            })
            .filter_map(|run| run.get("databaseId"))
            .map(|id| match id {
                Value::String(text) => text.clone(),
                Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::Array(_)
                | Value::Object(_) => id.to_string(),
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case::job(
        "https://github.com/o/r/actions/runs/4/job/5",
        Some("run rerun --job 5")
    )]
    #[case::run("https://github.com/o/r/actions/runs/4", Some("run rerun 4 --failed"))]
    #[case::foreign("https://ci.example.com/build/4", None)]
    fn a_link_is_rerun_by_its_job_else_its_run(#[case] link: &str, #[case] want: Option<&str>) {
        assert_eq!(ids(link).map(|ids| rerun(&ids).join(" ")).as_deref(), want);
    }
}
