//! The files that make a daemon reachable and single: socket path, pid file, hold checks. Port of `src/server-net.ts`.

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sha1::{Digest as _, Sha1};

/// `sockaddr_un` holds 104 bytes on macOS (108 on Linux); stay under the smaller.
const SOCKET_PATH_MAX: usize = 104;

/// An empty pid file this young is a daemon that created it and has not written its pid yet.
const PID_WRITE_GRACE: Duration = Duration::from_secs(2);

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

/// The pid a pid file holds: 0 for a missing or empty file, one with no number, or a negative one.
fn read_holder(file: &Path) -> u32 {
    fs::read_to_string(file)
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok())
        .unwrap_or(0)
}

/// The pid the pid file holds, or none when it is missing or not a pid.
#[must_use]
pub fn read_pid(file: &Path) -> Option<u32> {
    Some(read_holder(file)).filter(|item| *item > 0)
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

/// The inode at `path`, or none when nothing is there.
#[must_use]
pub fn inode_of(path: &Path) -> Option<u64> {
    fs::metadata(path).ok().map(|item| item.ino())
}

/// Write `pid` into `file` if no live process holds it. False when one does.
///
/// # Errors
///
/// Returns `Err` when the pid file cannot be created, written or read, or a stale one cannot be removed.
pub fn take_pid_file(
    file: &Path,
    alive: impl Fn(u32) -> bool,
    pid: u32,
    now: SystemTime,
) -> io::Result<bool> {
    for _ in 0..2 {
        match OpenOptions::new().write(true).create_new(true).open(file) {
            Ok(mut func) => {
                func.write_all(pid.to_string().as_bytes())?;
                return Ok(true);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
        let holder = read_holder(file);
        if holder == 0 {
            let young = fs::metadata(file)
                .and_then(|item| item.modified())
                // a file stamped after `now` was made by a start that began later: as young as it gets
                .is_ok_and(|time| now.duration_since(time).unwrap_or_default() < PID_WRITE_GRACE);
            if young {
                return Ok(false);
            }
        } else if holder != pid && alive(holder) {
            return Ok(false);
        }
        // stale: its process is gone. Another start may have replaced it since the read, so remove only the file still naming the dead holder
        if read_holder(file) == holder {
            match fs::remove_file(file) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
    }
    Ok(false)
}

/// Whether a running daemon still holds what makes it reachable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    Held,
    PidTaken,
    SocketReplaced,
}

/// What a daemon holds: the pid file naming it and the socket it bound.
///
/// A start that raced it, or a stop that cleared
/// the files, leaves it running with no client able to reach it, so it has to notice and go.
#[must_use]
pub fn hold_of(
    pid_in_file: Option<u32>,
    pid: u32,
    socket_inode: Option<u64>,
    bound_inode: Option<u64>,
) -> Hold {
    if pid_in_file != Some(pid) {
        return Hold::PidTaken;
    }
    match bound_inode {
        Some(right) if socket_inode != Some(right) => Hold::SocketReplaced,
        _ => Hold::Held,
    }
}

/// A hold check that reports a loss only on the second reading in a row: one failed read of the pid file proves nothing.
#[derive(Debug, Default, Clone, Copy)]
pub struct HoldTracker {
    lost_readings: u32,
}

impl HoldTracker {
    pub fn observe(&mut self, hold: Hold) -> Hold {
        self.lost_readings = if hold == Hold::Held {
            0
        } else {
            self.lost_readings + 1
        };
        if self.lost_readings >= 2 {
            hold
        } else {
            Hold::Held
        }
    }
}

/// On exit, remove the socket and pid file only while they are still this daemon's, so one that lost them leaves the new daemon's alone.
pub fn release_files(sock: &Path, pid_file: &Path, bound_inode: Option<u64>, pid: u32) {
    if bound_inode.is_some() && inode_of(sock) == bound_inode {
        let _removed = fs::remove_file(sock).is_ok();
    }
    if read_holder(pid_file) == pid {
        let _removed = fs::remove_file(pid_file).is_ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(Some(7), 7, Some(3), Some(3), Hold::Held)]
    #[case(Some(8), 7, Some(3), Some(3), Hold::PidTaken)]
    #[case(None, 7, Some(3), Some(3), Hold::PidTaken)]
    #[case(Some(7), 7, Some(4), Some(3), Hold::SocketReplaced)]
    #[case(Some(7), 7, None, Some(3), Hold::SocketReplaced)]
    fn names_what_is_held(
        #[case] pid_in_file: Option<u32>,
        #[case] pid: u32,
        #[case] sock: Option<u64>,
        #[case] bound: Option<u64>,
        #[case] want: Hold,
    ) {
        assert_eq!(hold_of(pid_in_file, pid, sock, bound), want);
    }

    #[test]
    fn tracker_reports_a_loss_on_the_second_reading_in_a_row() {
        let mut time = HoldTracker::default();
        let readings = [
            Hold::PidTaken,
            Hold::Held,
            Hold::PidTaken,
            Hold::SocketReplaced,
        ];
        let seen: Vec<Hold> = readings
            .into_iter()
            .map(|headers| time.observe(headers))
            .collect();
        assert_eq!(
            seen,
            [Hold::Held, Hold::Held, Hold::Held, Hold::SocketReplaced]
        );
    }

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
    fn a_live_holder_keeps_the_pid_file_and_a_dead_ones_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.pid");
        let now = SystemTime::now();
        assert!(take_pid_file(&file, |_| true, 100, now).unwrap());
        assert!(!take_pid_file(&file, |_| true, 200, now).unwrap());
        assert_eq!(fs::read_to_string(&file).unwrap(), "100");
        assert!(take_pid_file(&file, |_| false, 200, now).unwrap());
        assert_eq!(fs::read_to_string(&file).unwrap(), "200");
    }

    #[test]
    fn an_empty_pid_file_is_a_daemon_still_writing_not_a_dead_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.pid");
        let written = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let func = fs::File::create(&file).unwrap();
        func.set_modified(written).unwrap();
        assert!(!take_pid_file(&file, |_| false, 200, written + Duration::from_secs(1)).unwrap());
        assert!(take_pid_file(&file, |_| false, 200, written + Duration::from_secs(60)).unwrap());
    }

    #[test]
    fn an_empty_pid_file_stamped_after_the_clock_reading_is_still_being_written() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.pid");
        let written = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let func = fs::File::create(&file).unwrap();
        func.set_modified(written).unwrap();
        // the start that read `now` began before the other start created its file
        let now = written - Duration::from_secs(5);
        assert!(!take_pid_file(&file, |_| false, 200, now).unwrap());
    }

    #[test]
    fn release_removes_files_only_while_they_are_still_ours() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("obd.sock");
        let pid = dir.path().join("obd.pid");
        fs::write(&sock, "").unwrap();
        fs::write(&pid, "7").unwrap();
        let bound = inode_of(&sock);

        // another start replaced both: they stay. The new socket is written beside the old one first, since Linux can
        // give a new file the inode of one deleted a moment ago.
        let beside = dir.path().join("obd.sock.new");
        fs::write(&beside, "").unwrap();
        ob_fs::move_path(&beside, &sock).unwrap();
        fs::write(&pid, "8").unwrap();
        release_files(&sock, &pid, bound, 7);
        assert_eq!((sock.exists(), pid.exists()), (true, true));

        release_files(&sock, &pid, inode_of(&sock), 8);
        assert_eq!((sock.exists(), pid.exists()), (false, false));
    }

    #[test]
    fn pid_one_is_alive_and_an_absurd_pid_is_not() {
        assert!(pid_alive(1));
        assert!(!pid_alive(999_999_999));
    }
}
