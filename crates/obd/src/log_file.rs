//! obd's own log: `<meta>/logs/server.<pid>.<seq>.log`, one JSON line per `tracing` event, the shape `overbridge logs` reads.
//!
//! The daemon is started with no stderr, so without this file nothing it does (the passes, the sweep, the watch) leaves a trace.
//! A write that fails is dropped: logging never stops the daemon. A file rolls at [`FILE_MAX_BYTES`], and only the newest
//! [`FILES_KEPT`] files of the component stay.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;
use tracing_subscriber::fmt::MakeWriter;

/// The component the files belong to.
const COMPONENT: &str = "server";

/// A file rolls to the next sequence number past this size.
const FILE_MAX_BYTES: u64 = 1024 * 1024;

/// The longest message an engine-error record keeps.
const ERROR_MESSAGE_MAX: usize = 500;

/// How many files of the component stay, across sessions.
const FILES_KEPT: usize = 8;

struct Sink {
    dir: PathBuf,
    pid: u32,
    build: String,
    seq: u32,
    written: u64,
    file: Option<File>,
}

impl Sink {
    fn path(&self) -> PathBuf {
        self.dir
            .join(format!("{COMPONENT}.{}.{}.log", self.pid, self.seq))
    }

    fn open(&mut self) {
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(self.path())
            .ok();
        self.written = self
            .file
            .as_ref()
            .and_then(|file| file.metadata().ok())
            .map_or(0, |meta| meta.len());
    }

    fn append(&mut self, line: &str) {
        if self.file.is_none() || self.written >= FILE_MAX_BYTES {
            if self.file.is_some() {
                self.seq = self.seq.saturating_add(1);
            }
            self.open();
            prune(&self.dir);
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };

        if writeln!(file, "{line}").is_ok() {
            self.written = self
                .written
                .saturating_add(u64::try_from(line.len()).unwrap_or(0));
        }
    }
}

/// Keep the newest [`FILES_KEPT`] files of the component.
fn prune(dir: &Path) {
    let Ok(listing) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = listing
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();

            name.starts_with(&format!("{COMPONENT}.")) && name.ends_with(".log")
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();

    files.sort();
    let excess = files.len().saturating_sub(FILES_KEPT);

    for (_, path) in files.into_iter().take(excess) {
        drop(fs::remove_file(path));
    }
}

/// Record a warning or error event under `<meta>/engine-errors`, where the sidebar's hint and the errors view read.
/// The fingerprint ignores digits, so repeats of one failure group together.
fn record_error(meta: &Path, text: &str, build: &str, at_ms: u128) {
    let Some((level, msg)) = text
        .split_once(' ')
        .and_then(|(_, rest)| rest.trim().split_once(' '))
    else {
        return;
    };
    if level != "WARN" && level != "ERROR" {
        return;
    }
    let message: String = ob_shellview::redact_message(msg.trim())
        .chars()
        .take(ERROR_MESSAGE_MAX)
        .collect();
    let fp = message
        .bytes()
        .filter(|byte| !byte.is_ascii_digit())
        .fold(0xcbf2_9ce4_8422_2325_u64, |acc, byte| {
            (acc ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    let record = json!({
        "kind": "engine-error",
        "at": u64::try_from(at_ms).unwrap_or(u64::MAX),
        "fp": format!("{fp:016x}"),
        "component": COMPONENT,
        "message": message,
        "count": 1,
        "build": build,
    });
    let file = ob_history::store::file_for(&meta.join("engine-errors"), "@engine");
    drop(ob_history::store::append_record(&file, &record));
}

/// The JSON line of one formatted event (`<time> <LEVEL> <target>: <message>`); a line of another shape keeps its text as the message.
fn json_line(text: &str, pid: u32, build: &str) -> String {
    let text = text.trim_end();
    let parsed = text.split_once(' ').and_then(|(ts, rest)| {
        let (level, msg) = rest.trim_start().split_once(' ')?;

        Some((ts, level.to_ascii_lowercase(), msg.trim_start()))
    });
    let (ts, level, msg) = parsed.unwrap_or_else(|| ("", "info".to_owned(), text));

    json!({
        "ts": ts,
        "level": level,
        "component": COMPONENT,
        "pid": pid,
        "session": pid.to_string(),
        "build": build,
        "msg": msg,
    })
    .to_string()
}

/// The `tracing` writer: each event becomes a line of the log file.
#[derive(Clone)]
pub(crate) struct LogFile {
    sink: Arc<Mutex<Sink>>,
}

impl std::fmt::Debug for LogFile {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("LogFile").finish_non_exhaustive()
    }
}

impl LogFile {
    /// A log under `dir` (`<meta>/logs`, made when missing) for the process `pid` of `build`.
    #[must_use]
    pub(crate) fn new(dir: &Path, pid: u32, build: &str) -> Self {
        drop(fs::create_dir_all(dir));

        Self {
            sink: Arc::new(Mutex::new(Sink {
                dir: dir.to_path_buf(),
                pid,
                build: build.to_owned(),
                seq: 1,
                written: 0,
                file: None,
            })),
        }
    }
}

/// One event's write.
#[derive(Debug)]
pub(crate) struct Line(LogFile);

impl Write for Line {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut sink = self.0.sink.lock().unwrap_or_else(PoisonError::into_inner);
        let text = String::from_utf8_lossy(bytes);
        let line = json_line(&text, sink.pid, &sink.build);

        sink.append(&line);
        let meta = sink.dir.parent().map(Path::to_path_buf);
        let build = sink.build.clone();
        drop(sink);
        // outside the lock: the store's write must not hold up other threads' logging
        if let Some(meta) = meta {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_millis());
            record_error(&meta, &text, &build, now);
        }

        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for LogFile {
    type Writer = Line;

    fn make_writer(&'a self) -> Line {
        Line(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(
        "2026-12-22T08:00:00.123456Z  INFO obd: serving sock=/x\n",
        r#"{"ts":"2026-12-22T08:00:00.123456Z","level":"info","component":"server","pid":7,"session":"7","build":"b1","msg":"obd: serving sock=/x"}"#
    )]
    #[case(
        "2026-12-22T08:00:01Z  WARN obd::sweep_run: sweep failed\n",
        r#"{"ts":"2026-12-22T08:00:01Z","level":"warn","component":"server","pid":7,"session":"7","build":"b1","msg":"obd::sweep_run: sweep failed"}"#
    )]
    #[case(
        "oneword\n",
        r#"{"ts":"","level":"info","component":"server","pid":7,"session":"7","build":"b1","msg":"oneword"}"#
    )]
    fn an_event_becomes_one_json_line(#[case] text: &str, #[case] want: &str) {
        assert_eq!(json_line(text, 7, "b1"), want);
    }

    #[test]
    fn a_warning_is_an_engine_error_and_an_info_line_is_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = LogFile::new(&dir.path().join("logs"), 99, "b1");
        for event in [
            "2026-12-22T08:00:00Z  INFO obd: hello\n",
            "2026-12-22T08:00:01Z  WARN obd::sweep_run: sweep failed\n",
        ] {
            log.make_writer()
                .write_all(event.as_bytes())
                .expect("write");
        }

        let folder = dir.path().join("engine-errors");
        let got: Vec<String> = ob_history::store::read_records(&folder, "@engine", 0.0)
            .into_iter()
            .filter_map(|record| {
                if let ob_history::record::Record::EngineError(row) = record {
                    Some(row.message)
                } else {
                    None
                }
            })
            .collect();

        assert_eq!(got, ["obd::sweep_run: sweep failed"]);
    }

    #[test]
    fn events_land_in_the_session_file_and_old_files_are_pruned() {
        let dir = tempfile::tempdir().expect("tempdir");
        let logs = dir.path().join("logs");

        for old in 0..10 {
            fs::create_dir_all(&logs).expect("logs");
            fs::write(logs.join(format!("server.{old}.1.log")), "x").expect("old");
        }
        let log = LogFile::new(&logs, 99, "b1");

        log.make_writer()
            .write_all(b"2026-12-22T08:00:00Z  INFO obd: hello\n")
            .expect("write");

        let text = fs::read_to_string(logs.join("server.99.1.log")).expect("file");
        let kept = fs::read_dir(&logs).expect("dir").count();

        assert_eq!(
            (text.contains(r#""msg":"obd: hello""#), kept),
            (true, FILES_KEPT)
        );
    }
}
