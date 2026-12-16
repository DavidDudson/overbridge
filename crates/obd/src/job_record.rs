//! Job cost records for the passes obd runs: the Rust twin of `src/job-record.ts` and `src/job-meter.ts`. Each pass appends one
//! `JobRecord` tagged `impl: "rust"` to `<meta>/job-history/server.jsonl`, so `history --by jobs` lists TypeScript and Rust beside
//! each other.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ob_proto::history::{HistoryRecord, HookImpl, JobOutcome, JobRecord};
use rustix::time::{ClockId, clock_gettime};
use serde_json::Number;

use crate::pass::PassName;

/// Job records are small and old ones matter little (`JOB_HISTORY_MAX_BYTES` in `src/job-record.ts`).
pub const JOB_HISTORY_MAX_BYTES: u64 = 1024 * 1024;

static CHILDREN: AtomicU64 = AtomicU64::new(0);

/// Count one child process a pass started (the reclaim watchdog).
pub fn count_child() {
    CHILDREN.fetch_add(1, Ordering::Relaxed);
}

/// What a process has used so far; the difference of two readings is what a job cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JobUse {
    pub cpu_ms: u64,
    pub children: u64,
}

impl JobUse {
    /// This reading less an earlier one.
    #[must_use]
    pub const fn since(self, earlier: Self) -> Self {
        Self {
            cpu_ms: self.cpu_ms.saturating_sub(earlier.cpu_ms),
            children: self.children.saturating_sub(earlier.children),
        }
    }

    /// The reading now: this process's cpu time and the children counted so far.
    #[must_use]
    pub fn now() -> Self {
        let cpu = clock_gettime(ClockId::ProcessCPUTime);
        let secs = u64::try_from(cpu.tv_sec).unwrap_or(0);
        let nanos = u64::try_from(cpu.tv_nsec).unwrap_or(0);
        Self {
            cpu_ms: secs.saturating_mul(1000).saturating_add(nanos / 1_000_000),
            children: CHILDREN.load(Ordering::Relaxed),
        }
    }
}

/// The file the server's jobs share.
#[must_use]
pub fn path(meta: &Path) -> PathBuf {
    meta.join("job-history").join("server.jsonl")
}

/// The record of one finished run of `pass` that took `ms` and ended `ok` or `error`, at epoch ms `at`. No `gh` call is counted:
/// the Rust passes make none.
#[must_use]
pub fn record(pass: PassName, ms: u64, ok: bool, at: u64, used: JobUse) -> JobRecord {
    JobRecord {
        at,
        job: pass.name().to_owned(),
        ms: Number::from(ms),
        outcome: if ok {
            JobOutcome::Ok
        } else {
            JobOutcome::Error
        },
        exit: None,
        cpu_ms: Some(Number::from(used.cpu_ms)),
        children: Some(used.children),
        gh: Some(0),
        impl_: Some(HookImpl::Rust),
        extra: serde_json::Map::new(),
    }
}

/// Append `record` as one line (a single `write`, so a concurrent TypeScript writer never interleaves). Past `max_bytes` the older
/// half is dropped, as `fileStore` does.
pub fn append(meta: &Path, record: JobRecord, max_bytes: u64) -> io::Result<()> {
    let file = path(meta);
    if let Some(dir) = file.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let mut line = serde_json::to_string(&HistoryRecord::Job(Box::new(record)))?;
    line.push('\n');
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&file)?
        .write_all(line.as_bytes())?;

    if fs::metadata(&file)?.len() > max_bytes {
        let text = fs::read_to_string(&file)?;
        let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
        let kept = lines.get(lines.len() / 2..).unwrap_or_default();
        let mut out = kept.join("\n");
        out.push('\n');
        let tmp = file.with_extension("jsonl.tmp");
        fs::write(&tmp, out)?;
        fs::rename(&tmp, &file)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    const USED: JobUse = JobUse {
        cpu_ms: 12,
        children: 1,
    };

    fn line(pass: PassName, ms: u64, ok: bool) -> String {
        serde_json::to_string(&HistoryRecord::Job(Box::new(record(
            pass, ms, ok, 99, USED,
        ))))
        .unwrap()
    }

    #[rstest]
    #[case(PassName::Usage, 40, true, r#"{"at":99,"children":1,"cpuMs":12,"gh":0,"impl":"rust","job":"usage","kind":"job","ms":40,"outcome":"ok"}"#)]
    #[case(PassName::Reclaim, 7, false, r#"{"at":99,"children":1,"cpuMs":12,"gh":0,"impl":"rust","job":"reclaim","kind":"job","ms":7,"outcome":"error"}"#)]
    fn a_pass_is_one_rust_job_line(
        #[case] pass: PassName,
        #[case] ms: u64,
        #[case] ok: bool,
        #[case] expected: &str,
    ) {
        let written: serde_json::Value = serde_json::from_str(&line(pass, ms, ok)).unwrap();
        let want: serde_json::Value = serde_json::from_str(expected).unwrap();
        assert_eq!(written, want);
    }

    #[test]
    fn the_line_reads_back_as_the_same_record() {
        let back: HistoryRecord = serde_json::from_str(&line(PassName::Usage, 40, true)).unwrap();
        assert_eq!(
            back,
            HistoryRecord::Job(Box::new(record(PassName::Usage, 40, true, 99, USED)))
        );
    }

    #[rstest]
    #[case(JobUse { cpu_ms: 30, children: 3 }, JobUse { cpu_ms: 10, children: 1 }, JobUse { cpu_ms: 20, children: 2 })]
    #[case(JobUse { cpu_ms: 5, children: 0 }, JobUse { cpu_ms: 10, children: 1 }, JobUse::default())]
    fn use_is_a_delta_that_never_goes_negative(
        #[case] now: JobUse,
        #[case] before: JobUse,
        #[case] expected: JobUse,
    ) {
        assert_eq!(now.since(before), expected);
    }

    #[test]
    fn appends_lines_and_creates_the_store_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        for at in [1, 2] {
            append(
                dir.path(),
                record(PassName::Usage, 1, true, at, USED),
                JOB_HISTORY_MAX_BYTES,
            )
            .unwrap();
        }
        let text = fs::read_to_string(path(dir.path())).unwrap();
        assert_eq!(text.lines().count(), 2);
        let mode = fs::metadata(path(dir.path())).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn over_the_cap_the_older_half_goes() {
        let dir = tempfile::tempdir().unwrap();
        for at in 1..=4 {
            append(dir.path(), record(PassName::Usage, 1, true, at, USED), 400).unwrap();
        }
        let ats: Vec<u64> = fs::read_to_string(path(dir.path()))
            .unwrap()
            .lines()
            .map(|l| {
                serde_json::from_str::<serde_json::Value>(l).unwrap()["at"]
                    .as_u64()
                    .unwrap()
            })
            .collect();
        assert_eq!(ats, [3, 4]);
    }
}
