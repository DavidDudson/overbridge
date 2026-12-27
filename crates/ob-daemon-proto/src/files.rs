//! Where the daemon's files are, and who holds them.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use sha1::{Digest as _, Sha1};

/// `sockaddr_un` holds 104 bytes on macOS (108 on Linux); stay under the smaller.
const SOCKET_PATH_MAX: usize = 104;

/// `<root>/.overbridge`, where every daemon file lives.
#[must_use]
pub fn meta_dir(root: &Path) -> PathBuf {
    root.join(".overbridge")
}

/// `<meta>/<stem>.sock`, or a short path under `runtime_dir` when that would not fit. The same hash as the TS server
/// for the `server` stem, so both name one socket; other stems get a suffix.
#[must_use]
pub fn socket_path(root: &Path, stem: &str, uid: u32, runtime_dir: &Path) -> PathBuf {
    let direct = meta_dir(root).join(format!("{stem}.sock"));
    if direct.as_os_str().len() < SOCKET_PATH_MAX {
        return direct;
    }
    let digest = Sha1::digest(root.as_os_str().as_encoded_bytes());
    let hash = digest
        .iter()
        .take(6)
        .fold(String::new(), |mut text, right| {
            let _written = write!(text, "{right:02x}").is_ok();
            text
        });
    let suffix = if stem == "server" {
        String::new()
    } else {
        format!("-{stem}")
    };
    // the uid keeps another user on a shared /tmp from binding the name first
    runtime_dir.join(format!("overbridge-{uid}-{hash}{suffix}.sock"))
}

/// The pid the pid file holds, or none when it is missing or not a pid.
#[must_use]
pub fn read_pid(file: &Path) -> Option<u32> {
    fs::read_to_string(file)
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok())
        .filter(|item| *item > 0)
}

/// Whether a process with this pid exists (one we may not signal still counts).
#[must_use]
pub fn pid_alive(pid: u32) -> bool {
    use rustix::io::Errno;
    use rustix::process::{Pid, test_kill_process};

    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return false;
    };
    match test_kill_process(pid) {
        Ok(()) => true,
        Err(err) => err == Errno::PERM,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_path_sits_in_the_meta_dir_or_under_the_runtime_dir_when_too_deep() {
        let run = Path::new("/run/u");
        assert_eq!(
            socket_path(Path::new("/r"), "server", 1000, run),
            Path::new("/r/.overbridge/server.sock")
        );
        assert_eq!(
            socket_path(Path::new("/r"), "obd", 1000, run),
            Path::new("/r/.overbridge/obd.sock")
        );

        let deep = format!("/{}", "d".repeat(120));
        let server = socket_path(Path::new(&deep), "server", 1000, run);
        let obd = socket_path(Path::new(&deep), "obd", 1000, run);
        let (text, item) = (server.to_string_lossy(), obd.to_string_lossy());
        assert!(
            text.starts_with("/run/u/overbridge-1000-")
                && text.ends_with(".sock")
                && text.len() < SOCKET_PATH_MAX,
            "{text}"
        );
        assert_eq!(
            item.replace("-obd.sock", ".sock"),
            text,
            "same hash, stem suffix only"
        );
    }

    #[test]
    fn socket_hash_matches_the_ts_server() {
        // sha1sum of "/" + 120 x, first 12 hex chars: what createHash("sha1").update(root).digest("hex").slice(0, 12) gives
        let deep = format!("/{}", "x".repeat(120));
        let item = socket_path(Path::new(&deep), "server", 0, Path::new("/t"));
        assert_eq!(item, Path::new("/t/overbridge-0-ec74430704e8.sock"));
    }

    #[test]
    fn pid_one_is_alive_and_an_absurd_pid_is_not() {
        assert!(pid_alive(1));
        assert!(!pid_alive(999_999_999));
    }
}
