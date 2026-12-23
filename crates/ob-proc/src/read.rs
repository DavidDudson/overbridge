//! The readers: `/proc` on Linux, `ps` elsewhere. Ports the I/O half of `src/proc.ts`; the parsing is in `parse`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::model::{EnvProc, GroupProc, PROC_ENV_NAMES, Proc, ProcInfo};
use crate::parse::{self, ProcFiles, environ_value, stat_fields};
use crate::ps;

const PS_FIELDS: &str = "pid=,ppid=,stat=,comm=";

/// What one process's `cmdline` and `environ` said when it was first seen. Both are fixed for the life of a process
/// except across an `exec`, which changes `comm` unless the new program shares its name; the key is
/// (pid, start time, comm). Reading `environ` is most of a scan's cost, and a long-lived pid is read once.
#[derive(Debug)]
struct Seen {
    start: String,
    comm: String,
    cmdline: Option<Vec<u8>>,
    environ: Option<Vec<u8>>,
}

/// Per-process reads kept between scans (see `ProcFs::list_proc_info_cached`). It keeps only the environment entries
/// named at construction, so it stays a few dozen bytes per process.
#[derive(Debug)]
pub struct ProcCache {
    names: Vec<String>,
    cmdline: bool,
    seen: std::collections::HashMap<u32, Seen>,
}

impl ProcCache {
    /// A cache for scans that read the `names` variables, and the command line when `cmdline` is set.
    #[must_use]
    pub fn new(names: &[&str], cmdline: bool) -> Self {
        Self {
            names: names.iter().map(|count| (*count).to_owned()).collect(),
            cmdline,
            seen: std::collections::HashMap::new(),
        }
    }

    fn keep_env(&self, environ: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for entry in environ.split(|second| *second == 0) {
            let named = self.names.iter().any(|count| {
                entry.starts_with(count.as_bytes()) && entry.get(count.len()) == Some(&b'=')
            });
            if named {
                out.extend_from_slice(entry);
                out.push(0);
            }
        }
        out
    }
}

/// A `/proc` directory, real or a fixture.
#[derive(Debug, Clone)]
pub struct ProcFs {
    root: PathBuf,
    page_kb: u64,
}

/// The page size to assume when the kernel does not report one.
const DEFAULT_PAGE_KB: u64 = 4;

/// The kernel page size in KiB, from the `KernelPageSize` line of `/proc/self/smaps`.
fn kernel_page_kb(root: &Path) -> u64 {
    read_lossy(&root.join("self/smaps"))
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("KernelPageSize:"))
                .and_then(|value| value.trim().strip_suffix("kB")?.trim().parse().ok())
        })
        .filter(|kb| *kb > 0)
        .unwrap_or(DEFAULT_PAGE_KB)
}

fn read_lossy(path: &Path) -> Option<String> {
    std::fs::read(path)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

impl ProcFs {
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            page_kb: DEFAULT_PAGE_KB,
        }
    }

    /// Reads rss with pages of `page_kb` KiB.
    #[must_use]
    pub const fn with_page_kb(mut self, page_kb: u64) -> Self {
        self.page_kb = page_kb;
        self
    }

    /// The real `/proc`, when this system has one.
    #[must_use]
    pub fn system() -> Option<Self> {
        Path::new("/proc/self")
            .exists()
            .then(|| Self::new("/proc").with_page_kb(kernel_page_kb(Path::new("/proc"))))
    }

    fn pids(&self) -> Vec<u32> {
        std::fs::read_dir(&self.root).map_or_default(|dir| {
            dir.filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
                .collect()
        })
    }

    fn file(&self, pid: u32, name: &str) -> PathBuf {
        self.root.join(pid.to_string()).join(name)
    }

    fn stat(&self, pid: u32) -> Option<String> {
        read_lossy(&self.file(pid, "stat"))
    }

    #[must_use]
    pub fn read_proc(&self, pid: u32) -> Option<Proc> {
        parse::proc_stat(pid, &self.stat(pid)?)
    }

    #[must_use]
    pub fn list_procs(&self) -> Vec<Proc> {
        self.pids()
            .into_iter()
            .filter_map(|pid| self.read_proc(pid))
            .collect()
    }

    #[must_use]
    pub fn list_env_procs(&self, name: &str) -> Vec<EnvProc> {
        self.pids()
            .into_iter()
            .filter_map(|pid| {
                let stat = self.stat(pid)?;
                let env = std::fs::read(self.file(pid, "environ"))
                    .ok()
                    .and_then(|entry| environ_value(&entry, name));
                parse::env_proc_stat(pid, &stat, env)
            })
            .collect()
    }

    /// An exiting process has no cwd to read and holds no files, unlike one whose cwd is merely not ours to read.
    fn gone_or_exiting(&self, pid: u32) -> bool {
        const PF_EXITING: u64 = 0x4;

        let Some(stat) = self.stat(pid) else {
            return true;
        };
        let Some((_, fields)) = stat_fields(&stat) else {
            return false;
        };
        let flags: u64 = fields
            .get(6)
            .and_then(|flags| flags.parse().ok())
            .unwrap_or_default();

        matches!(fields.first(), Some(&("Z" | "X"))) || flags & PF_EXITING != 0
    }

    #[must_use]
    pub fn list_proc_info(&self, names: &[&str], with_cwd: bool) -> Option<Vec<ProcInfo>> {
        let uptime: f64 = read_lossy(&self.root.join("uptime"))?
            .split(' ')
            .next()?
            .trim()
            .parse()
            .ok()?;
        let infos = self
            .pids()
            .into_iter()
            .filter_map(|pid| {
                let stat = self.stat(pid)?;
                let cmdline = std::fs::read(self.file(pid, "cmdline")).ok()?;
                let environ = std::fs::read(self.file(pid, "environ")).ok();
                let files = ProcFiles {
                    stat: &stat,
                    cmdline: &cmdline,
                    environ: environ.as_deref(),
                    uptime_seconds: uptime,
                    page_kb: self.page_kb,
                };
                let mut info = parse::proc_info(pid, &files, names)?;
                if with_cwd {
                    info.cwd = std::fs::read_link(self.file(pid, "cwd"))
                        .ok()
                        .map(|path| path.to_string_lossy().into_owned());
                }
                Some(info)
            })
            .filter(|info| !with_cwd || info.cwd.is_some() || !self.gone_or_exiting(info.pid))
            .collect();
        Some(infos)
    }

    /// Make `cache` hold `pid`'s files for the process `stat` describes; false when its command line cannot be read.
    fn remember(&self, cache: &mut ProcCache, pid: u32, stat: &str) -> bool {
        let Some((comm, func)) = stat_fields(stat) else {
            return false;
        };
        let began = func.get(19).copied().unwrap_or("");
        if cache
            .seen
            .get(&pid)
            .is_some_and(|text_s| text_s.start == began && text_s.comm == comm)
        {
            return true;
        }
        let cmdline = if cache.cmdline {
            match std::fs::read(self.file(pid, "cmdline")) {
                Ok(ch) => Some(ch),
                Err(_) => return false,
            }
        } else {
            None
        };
        let environ = std::fs::read(self.file(pid, "environ"))
            .ok()
            .map(|err| cache.keep_env(&err));
        cache.seen.insert(
            pid,
            Seen {
                start: began.to_owned(),
                comm: comm.to_owned(),
                cmdline,
                environ,
            },
        );
        true
    }

    /// `list_proc_info` without the working directory, reading `cmdline` and `environ` once per process. Same
    /// answer unless a process `exec`s a program of the same name.
    #[must_use]
    pub fn list_proc_info_cached(&self, cache: &mut ProcCache) -> Option<Vec<ProcInfo>> {
        let uptime: f64 = read_lossy(&self.root.join("uptime"))?
            .split(' ')
            .next()?
            .trim()
            .parse()
            .ok()?;
        let pids = self.pids();
        cache.seen.retain(|pred, _| pids.contains(pred));
        let names: Vec<String> = cache.names.clone();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut infos = Vec::new();
        for pid in pids {
            let Some(stat) = self.stat(pid) else { continue };
            if !self.remember(cache, pid, &stat) {
                continue;
            }
            let Some(seen) = cache.seen.get(&pid) else {
                continue;
            };
            let files = ProcFiles {
                stat: &stat,
                cmdline: seen.cmdline.as_deref().unwrap_or(&[]),
                environ: seen.environ.as_deref(),
                uptime_seconds: uptime,
                page_kb: self.page_kb,
            };
            infos.extend(parse::proc_info(pid, &files, &names));
        }
        Some(infos)
    }

    /// `list_env_procs` reading `environ` once per process; `cache` must have been made for `name`.
    #[must_use]
    pub fn list_env_procs_cached(&self, name: &str, cache: &mut ProcCache) -> Vec<EnvProc> {
        let pids = self.pids();
        cache.seen.retain(|pred, _| pids.contains(pred));
        let mut out = Vec::new();
        for pid in pids {
            let Some(stat) = self.stat(pid) else { continue };
            if !self.remember(cache, pid, &stat) {
                continue;
            }
            let env = cache
                .seen
                .get(&pid)
                .and_then(|text_s| text_s.environ.as_deref())
                .and_then(|err| environ_value(err, name));
            out.extend(parse::env_proc_stat(pid, &stat, env));
        }
        out
    }

    /// Thread ids of `pid`; just `pid` when its task list cannot be read.
    #[must_use]
    pub fn thread_ids(&self, pid: u32) -> Vec<u32> {
        std::fs::read_dir(self.file(pid, "task")).map_or_else(
            |_| vec![pid],
            |entries| {
                entries
                    .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
                    .collect()
            },
        )
    }

    #[must_use]
    pub fn group_members(&self, pgid: u32) -> Vec<GroupProc> {
        self.pids()
            .into_iter()
            .filter_map(|pid| parse::group_stat(&self.stat(pid)?))
            .filter(|group| group.pgid == pgid && !group.state.starts_with('Z'))
            .collect()
    }
}

/// The process reader: `/proc` when there is one, else `ps`.
///
/// The `/proc` path reads files synchronously inside the
/// async methods (a scan is about a millisecond); a caller on a small runtime can wrap the call in `spawn_blocking`.
#[derive(Debug, Clone)]
pub struct Procs<Runner: ps::Runner = ps::System> {
    proc_fs: Option<ProcFs>,
    ps: Runner,
}

impl Procs<ps::System> {
    /// The reader for this machine.
    #[must_use]
    pub fn system() -> Self {
        Self::new(ProcFs::system(), ps::System::default())
    }
}

impl<Runner: ps::Runner> Procs<Runner> {
    #[must_use]
    pub const fn new(proc_fs: Option<ProcFs>, ps: Runner) -> Self {
        Self { proc_fs, ps }
    }

    async fn ps_procs(&self, args: &[&str]) -> Vec<Proc> {
        let mut full = vec!["-o", PS_FIELDS];
        full.extend_from_slice(args);
        let output = self.ps.run(&full).await;
        if output.status != Some(0) {
            return Vec::new();
        }
        output.stdout.lines().filter_map(parse::ps_line).collect()
    }

    /// The process `pid`, or `None` when it is gone.
    pub async fn read_proc(&self, pid: u32) -> Option<Proc> {
        match &self.proc_fs {
            Some(fs) => fs.read_proc(pid),
            None => self
                .ps_procs(&["-p", &pid.to_string()])
                .await
                .into_iter()
                .next(),
        }
    }

    /// Every process.
    pub async fn list_procs(&self) -> Vec<Proc> {
        match &self.proc_fs {
            Some(fs) => fs.list_procs(),
            None => self.ps_procs(&["-A"]).await,
        }
    }

    /// Whether `pid` is a live, non-zombie process.
    pub async fn pid_alive(&self, pid: u32) -> bool {
        self.read_proc(pid)
            .await
            .is_some_and(|path| !path.state.starts_with('Z'))
    }

    /// The live, non-zombie processes among `pids`, with at most one `ps` on macOS. A `ps` that times out or
    /// crashes answers "all alive": a reap built on it would otherwise kill every run.
    pub async fn pids_alive(&self, pids: &[u32]) -> HashSet<u32> {
        let unique: HashSet<u32> = pids.iter().copied().filter(|pid| *pid > 0).collect();
        let mut wanted: Vec<u32> = unique.into_iter().collect();
        wanted.sort_unstable();
        if let Some(fs) = &self.proc_fs {
            return wanted
                .into_iter()
                .filter(|pid| {
                    fs.read_proc(*pid)
                        .is_some_and(|info| !info.state.starts_with('Z'))
                })
                .collect();
        }
        if wanted.is_empty() {
            return HashSet::new();
        }
        let list = wanted
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let output = self.ps.run(&["-o", PS_FIELDS, "-p", &list]).await;
        alive_from_ps(&wanted, &output)
    }

    async fn ps_group_members(&self) -> Option<Vec<GroupProc>> {
        let output = self.ps.run(&["-A", "-o", "pgid=,stat=,time="]).await;
        if output.status != Some(0) || output.stdout.is_empty() {
            return None;
        }
        Some(
            output
                .stdout
                .lines()
                .filter_map(parse::group_line)
                .collect(),
        )
    }

    /// The live (non-zombie) processes of group `pgid`; `None` when `ps` fails.
    pub async fn group_members(&self, pgid: u32) -> Option<Vec<GroupProc>> {
        if let Some(fs) = &self.proc_fs {
            return Some(fs.group_members(pgid));
        }
        let all = self.ps_group_members().await?;
        Some(
            all.into_iter()
                .filter(|group| group.pgid == pgid && !group.state.starts_with('Z'))
                .collect(),
        )
    }

    /// True while any non-zombie process is in the group, even after its leader exits. When `ps` fails the group
    /// is assumed alive: nothing here may signal, so there is no second opinion.
    pub async fn group_alive(&self, pgid: u32) -> bool {
        self.group_members(pgid)
            .await
            .is_none_or(|members| !members.is_empty())
    }

    /// Total CPU seconds used so far by the live processes of group `pgid`.
    pub async fn group_cpu_seconds(&self, pgid: u32) -> f64 {
        self.group_members(pgid)
            .await
            .unwrap_or_default()
            .iter()
            .map(|group| group.cpu_seconds)
            .sum()
    }

    /// Every process with its nice value and environment variable `name`; `None` when `ps` fails.
    pub async fn list_env_procs(&self, name: &str) -> Option<Vec<EnvProc>> {
        if let Some(fs) = &self.proc_fs {
            return Some(fs.list_env_procs(name));
        }
        let output = self
            .ps
            .run(&["-AE", "-o", "pid=,ppid=,nice=,stat=,command="])
            .await;
        if output.status != Some(0) || output.stdout.is_empty() {
            return None;
        }
        Some(
            output
                .stdout
                .lines()
                .filter_map(|line| parse::env_ps_line(line, name))
                .collect(),
        )
    }

    /// Thread ids of `pid`: Linux keeps a nice per thread. macOS sets it per process.
    #[must_use]
    pub fn thread_ids(&self, pid: u32) -> Vec<u32> {
        self.proc_fs
            .as_ref()
            .map_or_else(|| vec![pid], |fs| fs.thread_ids(pid))
    }

    /// Every process this user can read, with usage and the `names` variables; `None` when the source fails.
    pub async fn list_proc_info(&self, names: &[&str], with_cwd: bool) -> Option<Vec<ProcInfo>> {
        if let Some(fs) = &self.proc_fs {
            return fs.list_proc_info(names, with_cwd);
        }
        let output = self
            .ps
            .run(&["-AE", "-o", "pid=,ppid=,pcpu=,rss=,time=,etime=,command="])
            .await;
        if output.status != Some(0) || output.stdout.is_empty() {
            return None;
        }
        Some(
            output
                .stdout
                .lines()
                .filter_map(|line| parse::info_ps_line(line, names))
                .collect(),
        )
    }

    /// `list_default` through `cache` (made with `PROC_ENV_NAMES` and the command line); the `ps` path ignores it.
    pub async fn list_default_cached(&self, cache: &mut ProcCache) -> Option<Vec<ProcInfo>> {
        match &self.proc_fs {
            Some(fs) => fs.list_proc_info_cached(cache),
            None => self.list_default().await,
        }
    }

    /// `list_env_procs` through `cache` (made for `name`, with no command line); the `ps` path ignores it.
    pub async fn list_env_procs_cached(
        &self,
        name: &str,
        cache: &mut ProcCache,
    ) -> Option<Vec<EnvProc>> {
        match &self.proc_fs {
            Some(fs) => Some(fs.list_env_procs_cached(name, cache)),
            None => self.list_env_procs(name).await,
        }
    }

    /// `list_proc_info` with the default overbridge variables and no cwd.
    pub async fn list_default(&self) -> Option<Vec<ProcInfo>> {
        self.list_proc_info(&PROC_ENV_NAMES, false).await
    }
}

/// The pids in `wanted` that a `ps -p` run lists as live (not zombies).
///
/// Only exit 0 (some listed) and 1 (none listed)
/// are an answer; a timeout, a crash or any other status leaves every pid alive, so a reap never kills on a failed `ps`.
#[must_use]
pub fn alive_from_ps(wanted: &[u32], output: &ps::Output) -> HashSet<u32> {
    if !matches!(output.status, Some(0 | 1)) {
        return wanted.iter().copied().collect();
    }
    output
        .stdout
        .lines()
        .filter_map(parse::ps_line)
        .filter(|path| wanted.contains(&path.pid) && !path.state.starts_with('Z'))
        .map(|path| path.pid)
        .collect()
}
