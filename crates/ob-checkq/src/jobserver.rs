//! One cargo job budget shared by the running checks.
//!
//! There is no daemon: each run brokers its own FIFO jobserver. Under one file lock a broker reads
//! what the other live runs hold and moves its FIFO towards a fair share. A run keeps its record
//! locked while it lives, so a killed run stops counting and its FIFO dies with it.

use std::path::PathBuf;

/// Where a run's broker keeps its files, and the jobs all runs share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Jobs {
    pub dir: PathBuf,
    pub budget: usize,
}

/// The tokens to add to (or, negative, take back from) a run holding `held`, beside runs holding
/// `others`. Every run has one job of its own that no token stands for, so only the rest is shared.
#[must_use]
pub fn grant(budget: usize, held: usize, others: &[usize]) -> isize {
    let runs = others.len().saturating_add(1);
    let extras = budget.saturating_sub(runs);
    let share = extras.div_ceil(runs);
    let free = extras.saturating_sub(others.iter().sum::<usize>().saturating_add(held));
    let signed = |count: usize| isize::try_from(count).unwrap_or(isize::MAX);

    if held < share {
        signed(share.saturating_sub(held).min(free))
    } else {
        0_isize.saturating_sub(signed(held.saturating_sub(share)))
    }
}

#[cfg(target_os = "linux")]
pub use linux::Broker;
#[cfg(not(target_os = "linux"))]
pub use other::Broker;

#[cfg(not(target_os = "linux"))]
mod other {
    use super::Jobs;

    /// Shared job budgets need FIFO jobservers, which are only set up on Linux.
    #[derive(Debug, Clone, Copy)]
    pub struct Broker;

    impl Broker {
        #[must_use]
        pub const fn start(_: &Jobs) -> Option<Self> {
            None
        }

        #[must_use]
        pub const fn env(&self) -> (String, String) {
            (String::new(), String::new())
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs::{self, File, OpenOptions, TryLockError};
    use std::io::{self, Read as _, Write as _};
    use std::os::unix::fs::OpenOptionsExt as _;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::fs::{CWD, Mode, OFlags, mkfifoat};

    use super::{Jobs, grant};

    /// How long a broker rests between looks at the other runs.
    const REST: Duration = Duration::from_millis(100);
    const LOCK_PAUSE: Duration = Duration::from_millis(5);
    /// About a second of pauses.
    const LOCK_TRIES: u32 = 200;
    static SEQUENCE: AtomicUsize = AtomicUsize::new(0);

    /// The files of one run.
    #[derive(Debug)]
    struct Own {
        jobs: Jobs,
        fifo_path: PathBuf,
        record_path: PathBuf,
        fifo: File,
        /// Locked for as long as the run lives.
        record: File,
        held: usize,
    }

    /// The lock all brokers share. Its holder may be a stopped process, so the wait for it is
    /// bounded: no run's start or end hangs on another.
    fn locked(dir: &Path) -> io::Result<File> {
        let file = File::create(dir.join("lock"))?;
        for _ in 0..LOCK_TRIES {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) => thread::park_timeout(LOCK_PAUSE),
                Err(TryLockError::Error(err)) => return Err(err),
            }
        }

        Err(io::ErrorKind::TimedOut.into())
    }

    /// The tokens a live run holds; a dead run's files are removed.
    fn held_by(record: &Path) -> Option<usize> {
        let file = File::open(record).ok()?;
        if file.try_lock().is_ok() {
            drop(fs::remove_file(record));
            drop(fs::remove_file(record.with_extension("fifo")));

            return None;
        }

        Some(fs::read_to_string(record).ok()?.parse().unwrap_or(0))
    }

    impl Own {
        fn create(jobs: &Jobs) -> io::Result<Self> {
            fs::create_dir_all(&jobs.dir)?;
            let dir = std::path::absolute(&jobs.dir)?;
            let name = format!(
                "{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            );
            let fifo_path = dir.join(format!("{name}.fifo"));
            let record_path = dir.join(format!("{name}.run"));
            // the lock keeps another broker from reading a record that is not locked yet
            let _guard = locked(&dir)?;
            drop(fs::remove_file(&fifo_path));
            mkfifoat(CWD, &fifo_path, Mode::RUSR | Mode::WUSR)?;
            let fifo = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(OFlags::NONBLOCK.bits().cast_signed())
                .open(&fifo_path)?;
            let record = File::create(&record_path)?;
            record.lock()?;

            Ok(Self {
                jobs: Jobs {
                    dir,
                    budget: jobs.budget,
                },
                fifo_path,
                record_path,
                fifo,
                record,
                held: 0,
            })
        }

        fn others(&self) -> io::Result<Vec<usize>> {
            Ok(fs::read_dir(&self.jobs.dir)?
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.extension().is_some_and(|ext| ext == "run") && *path != self.record_path
                })
                .filter_map(|path| held_by(&path))
                .collect())
        }

        fn publish(&self) -> io::Result<()> {
            fs::write(&self.record_path, self.held.to_string())
        }

        /// Add what the run is owed, take back what is idle in the FIFO, and say how many tokens
        /// are still to come back.
        fn settle(&mut self) -> io::Result<usize> {
            let _guard = locked(&self.jobs.dir)?;
            let delta = grant(self.jobs.budget, self.held, &self.others()?);
            let owed = if delta > 0 {
                let add = delta.unsigned_abs();
                self.fifo.write_all(&vec![b'+'; add])?;
                self.held = self.held.saturating_add(add);

                0
            } else {
                let mut back = vec![0; delta.unsigned_abs()];
                // an empty buffer reads nothing; an empty FIFO would block, so is an error
                let got = self.fifo.read(&mut back).unwrap_or(0);
                self.held = self.held.saturating_sub(got);

                back.len().saturating_sub(got)
            };
            self.publish()?;

            Ok(owed)
        }

        /// Keep the FIFO at the run's share until told to stop.
        fn serve(mut self, mut owed: usize, stop: &AtomicBool) {
            while !stop.load(Ordering::Relaxed) {
                self.rest(owed);
                owed = self.settle().unwrap_or(0);
            }
        }

        /// Wait for the next look: at once when a token comes back while some are owed.
        fn rest(&self, owed: usize) {
            if owed == 0 {
                thread::park_timeout(REST);

                return;
            }
            let wait = Timespec::try_from(REST).ok();
            let mut fds = [PollFd::new(&self.fifo, PollFlags::IN)];
            // either way the next look settles what there is
            let _ready = poll(&mut fds, wait.as_ref());
        }
    }

    impl Drop for Own {
        fn drop(&mut self) {
            drop(fs::remove_file(&self.record_path));
            drop(fs::remove_file(&self.fifo_path));
            drop(self.record.unlock());
        }
    }

    /// The jobserver of one run, served by a thread until dropped.
    #[derive(Debug)]
    pub struct Broker {
        auth: String,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Broker {
        /// The run's jobserver with its first share in it, or `None` when it cannot be set up: the
        /// run then keeps cargo's own job count.
        #[must_use]
        pub fn start(jobs: &Jobs) -> Option<Self> {
            let mut own = Own::create(jobs).ok()?;
            // cargo splits its flags on spaces
            let path = own.fifo_path.to_str().filter(|path| !path.contains(' '))?;
            let auth = format!("--jobserver-auth=fifo:{path}");
            let owed = own.settle().ok()?;
            let stop = Arc::new(AtomicBool::new(false));
            let stopped = Arc::clone(&stop);
            let thread = thread::Builder::new()
                .spawn(move || own.serve(owed, &stopped))
                .ok()?;

            Some(Self {
                auth,
                stop,
                thread: Some(thread),
            })
        }

        /// The variable that points cargo at this jobserver.
        #[must_use]
        pub fn env(&self) -> (String, String) {
            ("CARGO_MAKEFLAGS".to_owned(), self.auth.clone())
        }
    }

    impl Drop for Broker {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(thread) = self.thread.take() {
                thread.thread().unpark();
                drop(thread.join());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn grant_moves_a_run_towards_its_share() {
        for (name, budget, held, others, want) in [
            ("a lone run takes the whole budget", 28, 0, vec![], 27),
            ("a newcomer gets only what is free", 28, 0, vec![27], 0),
            ("the holder gives back its excess", 28, 27, vec![0], -14),
            (
                "the newcomer takes what was given back",
                28,
                0,
                vec![13],
                13,
            ),
            ("a settled pair stays put", 28, 13, vec![13], 0),
            ("more runs than jobs share nothing", 2, 0, vec![0, 0], 0),
        ] {
            assert_eq!(grant(budget, held, &others), want, "{name}");
        }
    }

    #[cfg(target_os = "linux")]
    mod brokers {
        use super::*;
        use pretty_assertions::assert_eq;
        use std::fs::{self, OpenOptions};
        use std::io::Read as _;
        use std::os::unix::fs::OpenOptionsExt as _;

        /// The FIFO a cargo under this broker would read, blocking or not.
        fn fifo(broker: &Broker, flags: i32) -> fs::File {
            let (_, auth) = broker.env();

            OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(flags)
                .open(auth.trim_start_matches("--jobserver-auth=fifo:"))
                .expect("open fifo")
        }

        /// Take every token a cargo could take from this broker now.
        fn drain(broker: &Broker) -> usize {
            let mut buf = [0; 64];

            fifo(broker, rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
                .read(&mut buf)
                .unwrap_or(0)
        }

        fn jobs(dir: &std::path::Path) -> Jobs {
            Jobs {
                dir: dir.to_path_buf(),
                budget: 8,
            }
        }

        #[test]
        fn concurrent_runs_split_the_budget() {
            let tmp = tempfile::tempdir().expect("tempdir");
            let first = Broker::start(&jobs(tmp.path())).expect("first");
            let second = Broker::start(&jobs(tmp.path())).expect("second");

            // blocks until the first run's broker has given back enough for the second's share
            fifo(&second, 0)
                .read_exact(&mut [0; 3])
                .expect("the second run's share");

            // 8 jobs: one of its own and 3 tokens each
            assert_eq!(drain(&first), 3);
            assert_eq!(drain(&second), 0);
        }

        #[test]
        fn a_dead_run_gives_its_tokens_back() {
            let tmp = tempfile::tempdir().expect("tempdir");
            // a killed run leaves its record behind, unlocked
            fs::write(tmp.path().join("999-0.run"), "7").expect("record");

            let lone = Broker::start(&jobs(tmp.path())).expect("broker");

            assert_eq!(drain(&lone), 7);
            assert!(!tmp.path().join("999-0.run").exists());
        }

        #[test]
        fn a_stuck_lock_holder_does_not_hang_a_start() {
            let tmp = tempfile::tempdir().expect("tempdir");
            let stuck = fs::File::create(tmp.path().join("lock")).expect("lock file");
            stuck.lock().expect("lock");

            assert!(Broker::start(&jobs(tmp.path())).is_none());
        }

        #[test]
        fn a_finished_run_leaves_no_files() {
            let tmp = tempfile::tempdir().expect("tempdir");
            drop(Broker::start(&jobs(tmp.path())).expect("broker"));

            let left: Vec<_> = fs::read_dir(tmp.path())
                .expect("dir")
                .filter_map(Result::ok)
                .map(|entry| entry.file_name())
                .collect();

            assert_eq!(left, vec![std::ffi::OsString::from("lock")]);
        }
    }
}
