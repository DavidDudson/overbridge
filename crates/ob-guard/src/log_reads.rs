//! Raw job-log reads (`gh run view --log`, `gh api .../logs`) and the `ci logs` command that answers them.

use std::sync::LazyLock;

use ob_shellview::js::{group, re, replace_with, words};
use regress::Regex;

use crate::gh_nudge::{API, READ};
use crate::gh_write::gh_write;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Log {
    Job,
    Run,
}

/// One log read: no id when the command names none that is a number, no repo when it names none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRead {
    pub log: Log,
    pub id: Option<u64>,
    pub repo: Option<String>,
}

static API_LOG: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"^["']?/?repos/(.+?)/actions/(jobs|runs)/([^/\s"']+)/logs(?:\?[^\s"']*)?["']?$"#,
        "",
    )
});

/// A command handed to the user to approve is theirs to run.
static REQUESTED: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b(?:overbridge|ws)\s+request\b[^;&|\n]*", "g"));

/// Flags of `gh run view` whose value is no run id.
const VALUE_FLAGS: [&str; 7] = ["-q", "--jq", "-t", "--template", "--json", "-b", "--branch"];

/// The words of `args`, without the close of a `$(...)`, subshell or backticks around the call.
fn bare_words(args: &str) -> impl Iterator<Item = &str> {
    words(args).map(|word| word.trim_end_matches([')', '`']))
}

fn id_of(word: &str) -> Option<u64> {
    word.trim_matches(['"', '\'']).parse().ok()
}

/// The repo's name in `owner/name`; none for a `{repo}` placeholder or a variable.
fn repo_name(slug: &str) -> Option<String> {
    slug.trim_matches(['"', '\''])
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty() && !name.contains(['{', '$', '<']))
        .map(str::to_owned)
}

/// `None` also for an earlier attempt, which `ci logs` does not read.
fn view_read(args: &str) -> Option<LogRead> {
    let mut words = bare_words(args);
    let mut logs = false;
    let mut job = None;
    let mut run = None;
    let mut repo = None;

    while let Some(word) = words.next() {
        match word {
            "--log" | "--log-failed" => logs = true,
            "-a" | "--attempt" => return None,
            "-j" | "--job" => job = Some(words.next().and_then(id_of)),
            "-R" | "--repo" => repo = words.next().and_then(repo_name),
            _ if VALUE_FLAGS.contains(&word) => {
                words.next();
            }
            _ if word.starts_with("--attempt=") => return None,
            _ => {
                if let Some(id) = word.strip_prefix("--job=") {
                    job = Some(id_of(id));
                } else if let Some(slug) = word
                    .strip_prefix("--repo=")
                    .or_else(|| word.strip_prefix("-R"))
                {
                    repo = repo_name(slug);
                } else if !word.starts_with('-') && run.is_none() {
                    run = id_of(word);
                }
            }
        }
    }

    let (log, id) = job.map_or((Log::Run, run), |job| (Log::Job, job));

    logs.then_some(LogRead { log, id, repo })
}

fn api_read(args: &str) -> Option<LogRead> {
    if gh_write(&format!("gh api {args}")).is_some() {
        return None;
    }

    bare_words(args).find_map(|word| {
        let found = API_LOG.find(word)?;
        let part = |index| group(&found, word, index).unwrap_or_default();

        Some(LogRead {
            log: if part(2) == "jobs" {
                Log::Job
            } else {
                Log::Run
            },
            id: id_of(part(3)),
            repo: repo_name(part(1)),
        })
    })
}

/// `view` is the command with its data dropped.
#[must_use]
pub fn log_reads(view: &str) -> Vec<LogRead> {
    let view = replace_with(&REQUESTED, view, true, |_| String::new());
    let views = READ.find_iter(&view).filter_map(|found| {
        let part = |index| group(&found, &view, index).unwrap_or_default();

        (part(2) == "run" && part(4).starts_with("view"))
            .then(|| view_read(&format!("{} {} {}", part(1), part(3), part(5))))
            .flatten()
    });
    let apis = API
        .find_iter(&view)
        .filter_map(|found| group(&found, &view, 1).and_then(api_read));

    views.chain(apis).collect()
}

/// The `ci logs` commands that answer `reads`; `repo` serves a read that names none.
#[must_use]
pub fn logs_commands(reads: &[LogRead], repo: &str) -> String {
    let mut commands: Vec<String> = reads
        .iter()
        .map(|read| {
            let flag = match read.log {
                Log::Job => "job",
                Log::Run => "run",
            };
            let id = read
                .id
                .map_or_else(|| "<id>".to_owned(), |id| id.to_string());
            let repo = read.repo.as_deref().unwrap_or(repo);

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
    #[case::repo_flag("gh -R o/lib run view 9 --log", "overbridge ci logs lib --run 9")]
    #[case::repo_after("gh run view 9 --repo=o/lib --log", "overbridge ci logs lib --run 9")]
    #[case::substitution("log=$(gh run view --job 5 --log)", "overbridge ci logs app --job 5")]
    #[case::substituted_api(
        "x=$(gh api repos/{owner}/{repo}/actions/jobs/7/logs)",
        "overbridge ci logs app --job 7"
    )]
    #[case::api_job(
        "gh api --allow-escape-sequences repos/o/app/actions/jobs/77/logs > /tmp/l",
        "overbridge ci logs app --job 77"
    )]
    #[case::api_run(
        "gh api '/repos/o/app/actions/runs/5/logs'",
        "overbridge ci logs app --run 5"
    )]
    #[case::variable(
        "gh api repos/o/app/actions/jobs/$id/logs",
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
    #[case::requested("overbridge request --why x -- gh run view 9 --log")]
    #[case::old_attempt("gh run view 9 --attempt 1 --log")]
    #[case::old_attempt_api("gh api repos/o/r/actions/runs/5/attempts/2/logs")]
    fn these_are_not_log_reads(#[case] cmd: &str) {
        assert_eq!(log_reads(cmd), Vec::<LogRead>::new());
    }
}
