//! Raw job-log reads (`gh run view --log`, `gh api .../logs`) and the `ci logs` command that answers them.

use std::sync::LazyLock;

use ob_shellview::js::{group, re, words};
use regress::Regex;

use crate::gh_nudge::{API, READ};
use crate::gh_write::gh_write;

/// One job or run log, by id; no id when the command names none that is a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogRead {
    Job(Option<u64>),
    Run(Option<u64>),
}

static API_LOG: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"^["']?/?repos/.+?/actions/(jobs|runs)/([^/\s"']+)(?:/attempts/[^/\s"']+)?/logs(?:\?[^\s"']*)?["']?$"#,
        "",
    )
});

/// Flags of `gh run view` whose value is no run id.
const VALUE_FLAGS: [&str; 10] = [
    "-R",
    "--repo",
    "-a",
    "--attempt",
    "-q",
    "--jq",
    "-t",
    "--template",
    "--json",
    "-b",
];

fn id_of(word: &str) -> Option<u64> {
    word.trim_matches(['"', '\'']).parse().ok()
}

fn view_read(args: &str) -> Option<LogRead> {
    let mut words = words(args);
    let mut logs = false;
    let mut job = None;
    let mut run = None;

    while let Some(word) = words.next() {
        match word {
            "--log" | "--log-failed" => logs = true,
            "-j" | "--job" => job = Some(words.next().and_then(id_of)),
            _ if VALUE_FLAGS.contains(&word) => {
                words.next();
            }
            _ => match word.strip_prefix("--job=") {
                Some(id) => job = Some(id_of(id)),
                None if !word.starts_with('-') && run.is_none() => run = id_of(word),
                None => {}
            },
        }
    }

    logs.then(|| job.map_or(LogRead::Run(run), LogRead::Job))
}

fn api_read(args: &str) -> Option<LogRead> {
    if gh_write(&format!("gh api {args}")).is_some() {
        return None;
    }

    words(args).find_map(|word| {
        let found = API_LOG.find(word)?;
        let id = group(&found, word, 2).and_then(id_of);

        Some(match group(&found, word, 1) {
            Some("jobs") => LogRead::Job(id),
            _ => LogRead::Run(id),
        })
    })
}

/// `view` is the command with its data dropped.
#[must_use]
pub fn log_reads(view: &str) -> Vec<LogRead> {
    let views = READ.find_iter(view).filter_map(|found| {
        let part = |index| group(&found, view, index).unwrap_or_default();

        (part(2) == "run" && part(4) == "view")
            .then(|| view_read(&format!("{} {}", part(1), part(5))))
            .flatten()
    });
    let apis = API
        .find_iter(view)
        .filter_map(|found| group(&found, view, 1).and_then(api_read));

    views.chain(apis).collect()
}

/// The `ci logs` commands that answer `reads`, for `repo`.
#[must_use]
pub fn logs_commands(reads: &[LogRead], repo: &str) -> String {
    let mut commands: Vec<String> = reads
        .iter()
        .map(|read| {
            let (flag, id) = match read {
                LogRead::Job(id) => ("job", id),
                LogRead::Run(id) => ("run", id),
            };
            let id = id.map_or_else(|| "<id>".to_owned(), |id| id.to_string());

            format!("overbridge ci logs {repo} --{flag} {id}")
        })
        .collect();

    commands.dedup();
    commands.join(" && ")
}

/// Why a raw job-log read is refused.
#[must_use]
pub fn refusal(reads: &[LogRead], repo: &str) -> String {
    format!(
        "raw job logs are the largest GitHub output there is. Run `{}` (the `ci_logs` tool): the failing step's end, trimmed and cached (`--tail <n>` for more lines). For output it does not print, use `overbridge request`",
        logs_commands(reads, repo)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case::run("gh run view 9 --log-failed", "overbridge ci logs app --run 9")]
    #[case::job("gh run view --job 456 --log", "overbridge ci logs app --job 456")]
    #[case::job_equals(
        "gh run view 9 --job=456 --log-failed",
        "overbridge ci logs app --job 456"
    )]
    #[case::repo_flag(
        "gh -R o/r run view --attempt 2 9 --log",
        "overbridge ci logs app --run 9"
    )]
    #[case::api_job(
        "gh api --allow-escape-sequences repos/o/r/actions/jobs/77/logs > /tmp/l",
        "overbridge ci logs app --job 77"
    )]
    #[case::api_run(
        "gh api '/repos/o/r/actions/runs/5/logs'",
        "overbridge ci logs app --run 5"
    )]
    #[case::api_attempt(
        "gh api repos/{owner}/{repo}/actions/runs/5/attempts/2/logs",
        "overbridge ci logs app --run 5"
    )]
    #[case::variable(
        "gh api repos/o/r/actions/jobs/$id/logs",
        "overbridge ci logs app --job <id>"
    )]
    #[case::two(
        "gh run view 1 --log; gh run view 2 --log",
        "overbridge ci logs app --run 1 && overbridge ci logs app --run 2"
    )]
    fn a_raw_log_read_names_the_command(#[case] cmd: &str, #[case] want: &str) {
        assert_eq!(logs_commands(&log_reads(cmd), "app"), want);
    }

    #[rstest]
    #[case::summary("gh run view 9")]
    #[case::job_summary("gh run view --job 456")]
    #[case::json("gh run view 9 --json status")]
    #[case::other_endpoint("gh api repos/o/r/actions/jobs/7")]
    #[case::delete("gh api -X DELETE repos/o/r/actions/runs/5/logs")]
    #[case::native("overbridge ci logs app --job 7")]
    fn these_are_not_log_reads(#[case] cmd: &str) {
        assert_eq!(log_reads(cmd), Vec::<LogRead>::new());
    }
}
