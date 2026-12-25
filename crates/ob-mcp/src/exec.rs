use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

use ob_fs::SystemPace;

use crate::json::Json;
use crate::server::{Exec, Ran, Spill};

#[derive(Debug)]
pub struct Subprocess {
    program: OsString,
}

impl Subprocess {
    #[must_use]
    pub const fn new(program: OsString) -> Self {
        Self { program }
    }

    fn command(&self, argv: &[String]) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(argv)
            .env(ob_job::calls::RECORDED_VAR, std::process::id().to_string());

        command
    }

    fn ran(&self, out: std::io::Result<Output>) -> Ran {
        match out {
            Ok(obj) => Ran {
                // a child killed by a signal exits 128+signal, as a shell reports it
                code: obj
                    .status
                    .code()
                    .or_else(|| {
                        obj.status
                            .signal()
                            .map(|string| 128_i32.saturating_add(string))
                    })
                    .unwrap_or(1),
                stdout: String::from_utf8_lossy(&obj.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&obj.stderr).into_owned(),
            },
            Err(err) => Ran {
                code: 127,
                stdout: String::new(),
                stderr: format!("cannot run {}: {err}", self.program.to_string_lossy()),
            },
        }
    }
}

impl Exec for Subprocess {
    fn run(&self, argv: &[String]) -> Ran {
        self.ran(self.command(argv).stdin(Stdio::null()).output())
    }

    fn run_until(&self, argv: &[String], stop: &AtomicBool) -> Ran {
        self.ran(ob_spawn::output_unless(&mut self.command(argv), stop))
    }

    fn delivered(&self, receipt: &str) {
        mark_delivered(receipt);
    }
}

fn mark_delivered(receipt: &str) {
    let Ok(receipt) = Json::parse(receipt) else {
        return;
    };
    let text = |key: &str| receipt.get(key).and_then(Json::as_str);
    let (Some(meta), Some(ws), Some(Json::Arr(ids))) =
        (text("meta"), text("ws"), receipt.get("ids"))
    else {
        return;
    };
    let ids: Vec<String> = ids
        .iter()
        .filter_map(Json::as_str)
        .map(String::from)
        .collect();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default();

    let _marked = ob_fs::inbox::mark_read(Path::new(meta), ws, &ids, &SystemPace, now);
}

/// UUID v4; none when the OS has no random bytes.
fn uuid() -> Option<String> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).ok()?;

    let name = u128::from_be_bytes(bytes);
    let name = (name & !(0xf_u128 << 76)) | (0x4_u128 << 76);
    let name = (name & !(0x3_u128 << 62)) | (0x2_u128 << 62);
    let hex = format!("{name:032x}");

    Some(format!(
        "{}-{}-{}-{}-{}",
        hex.get(0..8)?,
        hex.get(8..12)?,
        hex.get(12..16)?,
        hex.get(16..20)?,
        hex.get(20..32)?,
    ))
}

#[derive(Debug)]
pub struct FileSpill {
    dir: PathBuf,
}

impl FileSpill {
    #[must_use]
    pub const fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// As Node's `os.tmpdir()`: `TMPDIR`, `TMP`, `TEMP`, else `/tmp`.
    pub fn from_env() -> Self {
        let dir = ["TMPDIR", "TMP", "TEMP"]
            .iter()
            .filter_map(std::env::var_os)
            .find(|value| !value.is_empty())
            .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);

        Self::new(dir)
    }
}

impl Spill for FileSpill {
    fn save(&self, tool: &str, text: &str) -> Option<String> {
        let dir = self.dir.join("overbridge-replies");
        let ext = if text.starts_with(['[', '{']) {
            "json"
        } else {
            "txt"
        };
        let path = dir.join(format!("{tool}-{}.{ext}", uuid()?));

        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .ok()?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .ok()?;
        file.write_all(text.as_bytes()).ok()?;

        Some(path.to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn has_extension(path: &str, ext: &str) -> bool {
        Path::new(path).extension().is_some_and(|err| err == ext)
    }

    #[test]
    fn a_child_reports_its_exit_code_and_both_streams() {
        let exec = Subprocess::new(OsString::from("sh"));
        let ran = exec.run(&[
            String::from("-c"),
            String::from("echo out; echo err >&2; exit 3"),
        ]);
        assert_eq!(
            ran,
            Ran {
                code: 3,
                stdout: String::from("out\n"),
                stderr: String::from("err\n")
            }
        );
    }

    #[test]
    fn a_child_that_cannot_start_is_a_failed_call_not_a_crash() {
        let ran = Subprocess::new(OsString::from("/nonexistent/overbridge")).run(&[]);
        assert_eq!(ran.code, 127);
        assert!(
            ran.stderr.starts_with("cannot run /nonexistent/overbridge"),
            "{}",
            ran.stderr
        );
    }

    #[test]
    fn a_signalled_child_exits_128_plus_the_signal() {
        let exec = Subprocess::new(OsString::from("sh"));
        let ran = exec.run(&[String::from("-c"), String::from("kill -9 $$")]);
        assert_eq!(ran.code, 137);
    }

    #[test]
    fn a_stopped_child_is_killed_and_not_waited_out() {
        let exec = Subprocess::new(OsString::from("sleep"));
        let ran = exec.run_until(&[String::from("600")], &AtomicBool::new(true));
        assert_eq!(ran.code, 137);
    }

    #[test]
    fn a_delivery_marks_only_the_events_it_names() {
        let meta = tempfile::tempdir().unwrap();
        let push = |text: &str| {
            ob_fs::inbox::push(
                meta.path(),
                "w1",
                ob_fs::inbox::Notice::Info,
                text,
                &SystemPace,
            )
            .unwrap()
        };
        let (sent, other) = (push("sent"), push("other"));
        let receipt = serde_json::json!({ "meta": meta.path(), "ws": "w1", "ids": [sent] });

        Subprocess::new(OsString::from("true")).delivered(&receipt.to_string());

        let unread: Vec<String> = ob_fs::inbox::read(meta.path(), "w1")
            .into_iter()
            .filter(|event| event.read_at_ms.is_none())
            .map(|event| event.id)
            .collect();
        assert_eq!(unread, [other]);
    }

    #[test]
    fn a_spilled_reply_is_a_private_file_named_by_tool_and_kind() {
        let tmp = tempfile::tempdir().unwrap();
        let spill = FileSpill::new(tmp.path().to_path_buf());
        let json = spill.save("history", "[1,2]").unwrap();
        let text = spill.save("history", "plain").unwrap();

        assert!(
            json.contains("overbridge-replies/history-") && has_extension(&json, "json"),
            "{json}"
        );
        assert!(has_extension(&text, "txt"), "{text}");
        assert_eq!(fs::read_to_string(&json).unwrap(), "[1,2]");
        let mode =
            std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&json).unwrap().permissions());
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn uuids_are_version_4_and_differ() {
        let (arg, byte) = (uuid().unwrap(), uuid().unwrap());
        assert_eq!(arg.len(), 36);
        assert_eq!(arg.chars().nth(14), Some('4'));
        assert!(arg != byte, "two uuids differ");
    }
}
