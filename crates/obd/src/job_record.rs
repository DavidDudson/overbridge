//! Job cost records for the passes obd runs.
//!
//! Each pass appends one `JobRecord` tagged `impl: "rust"` to
//! `<meta>/job-history/server.jsonl`. The row, the append and the counters are shared with `ob` (`ob-job`, `ob-meter`).

use ob_proto::history::JobRecord;

pub(crate) use ob_job::{JOB_HISTORY_MAX_BYTES, append};
pub(crate) use ob_meter::{JobUse, count_child};

use crate::pass;

/// The record of one finished run of `pass` that took `ms` and ended `ok` or `error`, at epoch ms `at`.
#[must_use]
/// What a failed child last said on stderr, as `: <line>`; empty when it said nothing.
pub(crate) fn last_line(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr)
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map_or_else(String::new, |line| format!(": {line}"))
}

pub(crate) fn record(pass: pass::Name, ms: u64, ok: bool, at: u64, used: JobUse) -> JobRecord {
    ob_job::record(pass.name(), ms, ok, at, used)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_proto::history::HistoryRecord;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    const USED: JobUse = JobUse {
        cpu_ms: 12,
        children: 1,
        gh: 0,
    };

    #[rstest]
    #[case(pass::Name::Usage, 40, true, r#"{"at":99,"children":1,"cpuMs":12,"gh":0,"impl":"rust","job":"usage","kind":"job","ms":40,"outcome":"ok"}"#)]
    #[case(pass::Name::Reclaim, 7, false, r#"{"at":99,"children":1,"cpuMs":12,"gh":0,"impl":"rust","job":"reclaim","kind":"job","ms":7,"outcome":"error"}"#)]
    fn a_pass_is_one_rust_job_line(
        #[case] pass: pass::Name,
        #[case] ms: u64,
        #[case] ok: bool,
        #[case] expected: &str,
    ) {
        let line = serde_json::to_string(&HistoryRecord::Job(Box::new(record(
            pass, ms, ok, 99, USED,
        ))))
        .unwrap();
        let written: serde_json::Value = serde_json::from_str(&line).unwrap();
        let want: serde_json::Value = serde_json::from_str(expected).unwrap();

        assert_eq!(written, want);
    }
}
