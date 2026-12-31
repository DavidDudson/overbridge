//! Job cost rows for periodic commands and passes: each run appends a `JobRecord` tagged `impl: "rust"` to
//! `<meta>/job-history/server.jsonl` for `history --by jobs`. The counters live in `ob-meter`.

pub mod calls;
pub mod ci;
pub mod clicks;

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use ob_meter::gh::Ledger;
use ob_meter::{JobUse, clear_failed, failed};
use ob_proto::history::{HistoryRecord, HookImpl, JobOutcome, JobRecord};
use serde_json::{Number, json};

pub const JOB_HISTORY_MAX_BYTES: u64 = 1024 * 1024;

#[must_use]
pub fn path(meta: &Path) -> PathBuf {
    meta.join("job-history").join("server.jsonl")
}

/// `at` is epoch ms. The record carries no exit code; set `exit` on the row when the run has one.
#[must_use]
pub fn record(job: &str, ms: u64, ok: bool, at: u64, used: JobUse) -> JobRecord {
    JobRecord {
        at,
        job: job.to_owned(),
        ms: Number::from(ms),
        outcome: if ok {
            JobOutcome::Ok
        } else {
            JobOutcome::Error
        },
        exit: None,
        cpu_ms: Some(Number::from(used.cpu_ms)),
        children: Some(used.children),
        gh: Some(used.gh),
        impl_: Some(HookImpl::Rust),
        extra: serde_json::Map::new(),
    }
}

/// A single `write`, so concurrent writers never interleave. Past `max_bytes` the older half is dropped.
///
/// # Errors
/// Returns the I/O error when the directory cannot be created, the record cannot be serialised or written, or the trimmed file cannot be rewritten.
pub fn append(meta: &Path, record: JobRecord, max_bytes: u64) -> io::Result<()> {
    let mut line = serde_json::to_string(&HistoryRecord::Job(Box::new(record)))?;
    line.push('\n');
    append_lines(&path(meta), &line, max_bytes)
}

/// Where the GitHub spend rows go.
#[must_use]
pub fn spend_path(meta: &Path) -> PathBuf {
    meta.join("gh-spend").join("server.jsonl")
}

/// Writes down, and forgets, what this process has spent of GitHub's budgets, one row per caller and resource.
///
/// # Errors
/// As [`append`]; the rows are lost then.
pub fn append_spend(meta: &Path, ledger: &Ledger, at: u64) -> io::Result<()> {
    let lines = ledger
        .drain()
        .into_iter()
        .fold(String::new(), |mut lines, row| {
            let line = json!({
                "at": at,
                "caller": row.caller,
                "resource": row.resource.name(),
                "requests": row.spend.requests,
                "points": row.spend.points,
            });
            // writing into a String cannot fail
            writeln!(lines, "{line}").unwrap_or_default();
            lines
        });

    if lines.is_empty() {
        return Ok(());
    }
    append_lines(&spend_path(meta), &lines, JOB_HISTORY_MAX_BYTES)
}

fn append_lines(file: &Path, lines: &str, max_bytes: u64) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(file)?
        .write_all(lines.as_bytes())?;

    if fs::metadata(file)?.len() > max_bytes {
        let text = fs::read_to_string(file)?;
        let all: Vec<&str> = text.lines().filter(|left| !left.is_empty()).collect();
        let kept = all.get(all.len() / 2..).unwrap_or_default();
        let mut out = kept.join("\n");
        out.push('\n');
        ob_fs::write_atomic_mode(file, out.as_bytes(), 0o600)?;
    }
    Ok(())
}

/// Runs `run` and records its time, cost (cpu, children, `gh` calls) and outcome under `job`.
///
/// A non-zero exit or a `mark_failed` call is an `error` row, even with exit 0. `now` is the epoch ms clock.
/// `run` returns `None` when another implementation took the command and records its own row: nothing is written.
/// A failed append goes to `warn` and never changes the exit code.
pub fn timed(
    meta: &Path,
    job: &str,
    now: impl Fn() -> u64,
    warn: impl FnOnce(&io::Error),
    run: impl FnOnce() -> Option<i32>,
) -> Option<i32> {
    clear_failed();
    let start = now();
    let before = JobUse::now();
    let code = run()?;
    let used = JobUse::now().since(before);
    let end = now();
    let row = JobRecord {
        exit: Some(i64::from(code)),
        ..record(
            job,
            end.saturating_sub(start),
            code == 0 && !failed(),
            end,
            used,
        )
    };

    if let Err(err) = append(meta, row, JOB_HISTORY_MAX_BYTES) {
        warn(&err);
    }

    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_meter::gh::{Resource, Spend};
    use ob_meter::{count_gh, mark_failed};
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::cell::Cell;

    type Run = fn() -> Option<i32>;

    #[test]
    fn spend_is_written_once_as_one_row_a_caller_and_resource() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::new();
        let spend = Spend {
            requests: 2,
            points: 5,
        };
        ledger.add("top refresh", Resource::GraphQl, spend);

        append_spend(dir.path(), &ledger, 99).unwrap();
        append_spend(dir.path(), &ledger, 100).unwrap();

        assert_eq!(
            fs::read_to_string(spend_path(dir.path())).unwrap(),
            "{\"at\":99,\"caller\":\"top refresh\",\"resource\":\"graphql\",\"requests\":2,\"points\":5}\n"
        );
    }

    const USED: JobUse = JobUse {
        cpu_ms: 12,
        children: 1,
        gh: 2,
    };

    fn rows(meta: &Path) -> Vec<serde_json::Value> {
        fs::read_to_string(path(meta))
            .unwrap()
            .lines()
            .map(|left| serde_json::from_str(left).unwrap())
            .collect()
    }

    #[rstest]
    #[case("top-refresh", 40, true, Some(0), r#"{"at":99,"children":1,"cpuMs":12,"exit":0,"gh":2,"impl":"rust","job":"top-refresh","kind":"job","ms":40,"outcome":"ok"}"#)]
    #[case("usage", 7, false, None, r#"{"at":99,"children":1,"cpuMs":12,"gh":2,"impl":"rust","job":"usage","kind":"job","ms":7,"outcome":"error"}"#)]
    fn a_run_is_one_rust_job_line(
        #[case] job: &str,
        #[case] ms: u64,
        #[case] ok: bool,
        #[case] exit: Option<i64>,
        #[case] expected: &str,
    ) {
        let row = JobRecord {
            exit,
            ..record(job, ms, ok, 99, USED)
        };
        let line = serde_json::to_string(&HistoryRecord::Job(Box::new(row.clone()))).unwrap();
        let written: serde_json::Value = serde_json::from_str(&line).unwrap();
        let want: serde_json::Value = serde_json::from_str(expected).unwrap();

        assert_eq!(written, want);
        assert_eq!(
            serde_json::from_str::<HistoryRecord>(&line).unwrap(),
            HistoryRecord::Job(Box::new(row))
        );
    }

    #[test]
    fn appends_lines_and_creates_the_store_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        for at in [1, 2] {
            append(
                dir.path(),
                record("usage", 1, true, at, USED),
                JOB_HISTORY_MAX_BYTES,
            )
            .unwrap();
        }
        assert_eq!(rows(dir.path()).len(), 2);
        let mode = fs::metadata(path(dir.path())).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn over_the_cap_the_older_half_goes() {
        let dir = tempfile::tempdir().unwrap();
        for at in 1..=4 {
            append(dir.path(), record("usage", 1, true, at, USED), 400).unwrap();
        }
        let ats: Vec<u64> = rows(dir.path())
            .iter()
            .map(|result| result["at"].as_u64().unwrap())
            .collect();
        assert_eq!(ats, [3, 4]);
    }

    /// One test, because the failed flag and the counters are process-wide.
    #[test]
    fn a_timed_run_records_its_exit_cost_and_the_failed_flag() {
        let dir = tempfile::tempdir().unwrap();
        let tick = Cell::new(1000_u64);
        let now = || {
            tick.set(tick.get() + 50);
            tick.get()
        };
        let runs: [(&str, Run); 4] = [
            ("ok-job", || {
                count_gh();
                Some(0)
            }),
            ("failed-job", || Some(2)),
            ("kept-rows-job", || {
                mark_failed();
                Some(0)
            }),
            ("fell-back-job", || None),
        ];

        for (job, run) in runs {
            timed(dir.path(), job, now, |_| (), run);
        }
        // The last run's flag must not leak.
        assert_eq!(timed(dir.path(), "after", now, |_| (), || Some(0)), Some(0));

        let got: Vec<(String, String, i64, u64)> = rows(dir.path())
            .iter()
            .map(|result| {
                (
                    result["job"].as_str().unwrap().to_owned(),
                    result["outcome"].as_str().unwrap().to_owned(),
                    result["exit"].as_i64().unwrap(),
                    result["ms"].as_u64().unwrap(),
                )
            })
            .collect();

        assert_eq!(
            got,
            [
                ("ok-job".to_owned(), "ok".to_owned(), 0, 50),
                ("failed-job".to_owned(), "error".to_owned(), 2, 50),
                ("kept-rows-job".to_owned(), "error".to_owned(), 0, 50),
                ("after".to_owned(), "ok".to_owned(), 0, 50),
            ]
        );
        assert_eq!(rows(dir.path())[0]["gh"], 1);

        // An unwritable store warns and keeps the exit code.
        let blocked = dir.path().join("meta");
        fs::write(&blocked, "a file where the folder should be").unwrap();
        let warned = Cell::new(false);

        assert_eq!(
            timed(&blocked, "x", || 1, |_| warned.set(true), || Some(7)),
            Some(7)
        );
        assert!(warned.get());
    }
}
