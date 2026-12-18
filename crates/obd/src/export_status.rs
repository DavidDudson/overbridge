//! `<meta>/export/status.json`: when the live stats export was last written and how.
//!
//! Byte-compatible with the TS writer
//! (`src/export-status.ts`), so either side reads what the other wrote. The literals in the tests are what `JSON.stringify` of
//! that module's `statusAfterSuccess` and `statusAfterFailure` printed.

use std::fs;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::export::Mode;

/// The status on disk. Keys serialize in the TS object's order: the success fields, then the failure fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    #[serde(rename = "v")]
    pub value: u8,
    /// The export file this status describes.
    pub path: String,
    pub mode: Mode,
    /// Epoch ms when the last export that succeeded started; 0 before the first.
    pub exported_at: u64,
    pub lines: u64,
    pub duration_ms: u64,
    /// Epoch ms when the last export that read `gh` started; 0 before the first.
    pub online_at: u64,
    /// Why the last attempt failed; the fields above still describe the export on disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_at: Option<u64>,
}

impl Status {
    /// When the export that this status describes ended.
    #[must_use]
    pub(crate) const fn ended_at(&self) -> u64 {
        self.exported_at.saturating_add(self.duration_ms)
    }
}

/// What a finished export tells the status.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Success<'a> {
    pub path: &'a str,
    pub mode: Mode,
    pub started_at: u64,
    pub duration_ms: u64,
    pub lines: u64,
}

/// What a failed attempt tells the status.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Failure<'a> {
    pub path: &'a str,
    pub mode: Mode,
    pub at: u64,
    pub error: &'a str,
}

/// `<meta>/export/status.json`.
#[must_use]
pub(crate) fn status_file(meta: &Path) -> PathBuf {
    meta.join("export").join("status.json")
}

/// `<meta>/export/overbridge-stats.jsonl`: where `stats export` writes without `--out`.
#[must_use]
pub(crate) fn export_path(meta: &Path) -> PathBuf {
    meta.join("export").join("overbridge-stats.jsonl")
}

/// The status after an export of `lines` lines that started at `started_at`.
#[must_use]
pub(crate) fn after_success(previous: Option<&Status>, item: &Success<'_>) -> Status {
    Status {
        value: 1,
        path: item.path.to_owned(),
        exported_at: item.started_at,
        mode: item.mode,
        lines: item.lines,
        duration_ms: item.duration_ms,
        online_at: if item.mode == Mode::Online {
            item.started_at
        } else {
            previous.map_or(0, |entry| entry.online_at)
        },
        error: None,
        failed_at: None,
    }
}

/// The status after a failed attempt: what is on disk is unchanged, so the last success stays.
#[must_use]
pub(crate) fn after_failure(previous: Option<&Status>, item: &Failure<'_>) -> Status {
    let base = previous.cloned().unwrap_or_else(|| Status {
        value: 1,
        path: item.path.to_owned(),
        exported_at: 0,
        mode: item.mode,
        lines: 0,
        duration_ms: 0,
        online_at: 0,
        error: None,
        failed_at: None,
    });
    Status {
        error: Some(item.error.to_owned()),
        failed_at: Some(item.at),
        ..base
    }
}

/// The status on disk, or none when it is missing or unreadable; a missing number reads as 0, as in TS.
#[must_use]
pub(crate) fn read_status(file: &Path) -> Option<Status> {
    let raw: Value = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;
    let obj = raw.as_object()?;
    if obj.get("v")?.as_u64() != Some(1) {
        return None;
    }
    let mode = match obj.get("mode")?.as_str()? {
        "offline" => Mode::Offline,
        "online" => Mode::Online,
        _ => return None,
    };
    let number = |key: &str| obj.get(key).and_then(Value::as_u64).unwrap_or(0);
    Some(Status {
        value: 1,
        path: obj.get("path")?.as_str()?.to_owned(),
        exported_at: number("exportedAt"),
        mode,
        lines: number("lines"),
        duration_ms: number("durationMs"),
        online_at: number("onlineAt"),
        error: obj.get("error").and_then(Value::as_str).map(str::to_owned),
        failed_at: obj.get("failedAt").and_then(Value::as_u64),
    })
}

/// Write by rename, so a reader never sees half a file; 0600 like the export.
///
/// # Errors
///
/// Returns `Err` when the directory cannot be created, the status cannot be serialised or the file cannot be written.
pub(crate) fn write_status(file: &Path, status: &Status) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    ob_fs::write_atomic_mode(file, serde_json::to_string(status)?.as_bytes(), 0o600)
        .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    const OK: &str = r#"{"v":1,"path":"/m/export/overbridge-stats.jsonl","mode":"online","exportedAt":1760000000000,"lines":12,"durationMs":340,"onlineAt":1760000000000}"#;
    const FAILED: &str = r#"{"v":1,"path":"/m/export/overbridge-stats.jsonl","mode":"online","exportedAt":1760000000000,"lines":12,"durationMs":340,"onlineAt":1760000000000,"error":"boom","failedAt":1760000060000}"#;

    fn ok() -> Status {
        Status {
            value: 1,
            path: "/m/export/overbridge-stats.jsonl".to_owned(),
            exported_at: 1_760_000_000_000,
            mode: Mode::Online,
            lines: 12,
            duration_ms: 340,
            online_at: 1_760_000_000_000,
            error: None,
            failed_at: None,
        }
    }

    #[test]
    fn the_status_is_the_json_the_ts_writer_makes() {
        let failed = after_failure(
            Some(&ok()),
            &Failure {
                path: "/m/export/overbridge-stats.jsonl",
                mode: Mode::Offline,
                at: 1_760_000_060_000,
                error: "boom",
            },
        );

        assert_eq!(serde_json::to_string(&ok()).unwrap(), OK);
        assert_eq!(serde_json::to_string(&failed).unwrap(), FAILED);
    }

    #[rstest]
    #[case::ok(OK, Some(ok()))]
    #[case::failed(FAILED, Some(Status { error: Some("boom".to_owned()), failed_at: Some(1_760_000_060_000), ..ok() }))]
    #[case::missing_numbers(
        r#"{"v":1,"path":"/p","mode":"offline"}"#,
        Some(Status { value: 1, path: "/p".to_owned(), exported_at: 0, mode: Mode::Offline, lines: 0, duration_ms: 0, online_at: 0, error: None, failed_at: None })
    )]
    #[case::other_version(r#"{"v":2,"path":"/p","mode":"offline"}"#, None)]
    #[case::bad_mode(r#"{"v":1,"path":"/p","mode":"fast"}"#, None)]
    #[case::no_path(r#"{"v":1,"mode":"offline"}"#, None)]
    #[case::not_json("{", None)]
    fn reads_what_the_ts_writer_wrote(#[case] text: &str, #[case] want: Option<Status>) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("status.json");
        fs::write(&file, text).unwrap();

        assert_eq!(read_status(&file), want);
    }

    #[rstest]
    #[case::online_sets_it(Mode::Online, Some(500), 1_000)]
    #[case::offline_keeps_the_last_online(Mode::Offline, Some(500), 500)]
    #[case::offline_first_run(Mode::Offline, None, 0)]
    fn only_an_online_export_moves_online_at(
        #[case] mode: Mode,
        #[case] previous: Option<u64>,
        #[case] want: u64,
    ) {
        let before = previous.map(|online_at| Status { online_at, ..ok() });
        let after = after_success(
            before.as_ref(),
            &Success {
                path: "/p",
                mode,
                started_at: 1_000,
                duration_ms: 7,
                lines: 3,
            },
        );

        assert_eq!(after.online_at, want);
        assert_eq!(after.exported_at, 1_000);
        assert_eq!(after.error, None);
    }

    #[test]
    fn a_failure_with_no_history_starts_from_zeros() {
        let after = after_failure(
            None,
            &Failure {
                path: "/p",
                mode: Mode::Online,
                at: 9,
                error: "x",
            },
        );

        assert_eq!(
            serde_json::to_string(&after).unwrap(),
            r#"{"v":1,"path":"/p","mode":"online","exportedAt":0,"lines":0,"durationMs":0,"onlineAt":0,"error":"x","failedAt":9}"#
        );
    }

    #[test]
    fn write_then_read_round_trips_with_private_modes() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let file = status_file(dir.path());

        write_status(&file, &ok()).unwrap();

        assert_eq!(fs::read_to_string(&file).unwrap(), OK);
        assert_eq!(read_status(&file), Some(ok()));
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::read_dir(file.parent().unwrap()).unwrap().count(),
            1,
            "no temp file is left behind"
        );
    }
}
