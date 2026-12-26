//! A bounded line log: `<dir>/<component>.<pid>.<seq>.log`, the names `overbridge logs` reads.
//!
//! A file rolls at [`FILE_MAX_BYTES`], and only the newest [`FILES_KEPT`] files of the component stay, plus any file of another
//! process that still runs. A write that fails is dropped: logging never stops the caller.

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rustix::io::Errno;
use rustix::process::{Pid, test_kill_process};

/// A file rolls to the next sequence number past this size.
pub const FILE_MAX_BYTES: u64 = 1024 * 1024;

/// How many files of a component stay, across processes.
pub const FILES_KEPT: usize = 8;

/// One process's log of one component.
#[derive(Debug)]
pub struct RollingLog {
    dir: PathBuf,
    component: &'static str,
    pid: u32,
    seq: u32,
    written: u64,
    file: Option<File>,
}

impl RollingLog {
    /// Touches nothing: the folder and file are made by the first append.
    #[must_use]
    pub fn new(dir: &Path, component: &'static str, pid: u32) -> Self {
        Self {
            dir: dir.to_path_buf(),
            component,
            pid,
            seq: 1,
            written: 0,
            file: None,
        }
    }

    /// The folder the files are in.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn open(&mut self) {
        drop(fs::create_dir_all(&self.dir));
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(
                self.dir
                    .join(format!("{}.{}.{}.log", self.component, self.pid, self.seq)),
            )
            .ok();
        self.written = self
            .file
            .as_ref()
            .and_then(|file| file.metadata().ok())
            .map_or(0, |meta| meta.len());
    }

    /// Append `line` and its newline.
    pub fn append(&mut self, line: &str) {
        if self.file.is_none() || self.written >= FILE_MAX_BYTES {
            if self.file.is_some() {
                self.seq = self.seq.saturating_add(1);
            }
            self.open();
            prune(&self.dir, self.component, self.pid);
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };

        if file.write_all(format!("{line}\n").as_bytes()).is_ok() {
            self.written = self
                .written
                .saturating_add(u64::try_from(line.len()).unwrap_or(0))
                .saturating_add(1);
        }
    }
}

/// Another process's file is left alone while that process runs.
fn held_elsewhere(name: &str, own: u32) -> bool {
    name.split('.')
        .nth(1)
        .and_then(|pid| pid.parse::<u32>().ok())
        .filter(|pid| *pid != own)
        .and_then(|pid| Pid::from_raw(i32::try_from(pid).ok()?))
        .is_some_and(|pid| test_kill_process(pid) != Err(Errno::SRCH))
}

fn prune(dir: &Path, component: &str, own: u32) {
    let Ok(listing) = fs::read_dir(dir) else {
        return;
    };
    let prefix = format!("{component}.");
    let mut files: Vec<(SystemTime, PathBuf, String)> = listing
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let ours = name.starts_with(&prefix)
                && Path::new(&name).extension().is_some_and(|ext| ext == "log");
            let modified = entry.metadata().ok()?.modified().ok()?;

            ours.then(|| (modified, entry.path(), name))
        })
        .collect();

    files.sort();
    let excess = files.len().saturating_sub(FILES_KEPT);

    for (_, path, _) in files
        .into_iter()
        .take(excess)
        .filter(|(_, _, name)| !held_elsewhere(name, own))
    {
        drop(fs::remove_file(path));
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    // Above the kernel's largest pid, so no test file belongs to a live process.
    const DEAD: u32 = 5_000_000;

    #[test]
    fn old_files_are_pruned_and_a_running_processs_file_stays() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        fs::create_dir_all(&logs).unwrap();
        let live = logs.join(format!("gui.{}.1.log", std::process::id()));
        fs::write(&live, "x").unwrap();
        for old in 0..10 {
            fs::write(logs.join(format!("gui.{}.1.log", DEAD + old)), "x").unwrap();
        }
        File::options()
            .write(true)
            .open(&live)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH)
            .unwrap();
        let mut log = RollingLog::new(&logs, "gui", DEAD + 99);

        log.append("hello");

        let own = fs::read_to_string(logs.join(format!("gui.{}.1.log", DEAD + 99))).unwrap();
        let kept = fs::read_dir(&logs).unwrap().count();
        assert_eq!(
            (own.as_str(), kept, live.exists()),
            ("hello\n", FILES_KEPT + 1, true)
        );
    }

    #[test]
    fn a_full_file_rolls_to_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = RollingLog::new(dir.path(), "gui", DEAD);

        log.append(&"x".repeat(usize::try_from(FILE_MAX_BYTES).unwrap()));
        log.append("next");

        let second = fs::read_to_string(dir.path().join(format!("gui.{DEAD}.2.log"))).unwrap();
        assert_eq!(second, "next\n");
    }
}
