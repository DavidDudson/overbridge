//! The Linux reader over a fake `/proc` tree, and the `ps` reader over canned output.
#![allow(
    clippy::expect_used,
    clippy::float_cmp,
    clippy::str_to_string,
    clippy::format_collect,
    reason = "test fixtures: exact literals, loud panics, readable strings"
)]

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Mutex;

use ob_proc::model::ProcInfo;
use ob_proc::read::alive_from_ps;
use ob_proc::subagents::list_subagents;
use ob_proc::{ProcCache, ProcFs, Procs, PsResult, PsRunner};
use pretty_assertions::assert_eq;
use tempfile::TempDir;

/// `/proc/<pid>/stat` with the fields the readers use: state, ppid, pgrp, utime (11), stime (12), nice (16),
/// starttime (19), rss pages (21).
struct StatLine<'a> {
    pid: u32,
    comm: &'a str,
    state: &'a str,
    parent: u32,
    group: u32,
    ticks: (u32, u32),
    nice: i32,
    start: u32,
    rss: u32,
}

fn stat_line(fields: &StatLine<'_>) -> String {
    let StatLine {
        pid,
        comm,
        state,
        parent,
        group,
        ticks,
        nice,
        start,
        rss,
    } = *fields;
    let (user, system) = ticks;
    format!(
        "{pid} ({comm}) {state} {parent} {group} 0 0 0 0 0 0 0 0 {user} {system} 0 0 20 {nice} 1 0 {start} 0 {rss} 0\n"
    )
}

/// Six hours: a marker this old is a leaked one.
const LEAK_MS: f64 = 21_600_000.0;

fn add_proc(root: &Path, pid: u32, stat: &str, cmdline: &[&str], environ: &[&str]) {
    let dir = root.join(pid.to_string());
    fs::create_dir_all(dir.join("task").join(pid.to_string())).expect("task dir");
    fs::write(dir.join("stat"), stat).expect("stat");
    fs::write(
        dir.join("cmdline"),
        cmdline
            .iter()
            .map(|arg| format!("{arg}\0"))
            .collect::<String>(),
    )
    .expect("cmdline");
    fs::write(
        dir.join("environ"),
        environ
            .iter()
            .map(|arg| format!("{arg}\0"))
            .collect::<String>(),
    )
    .expect("environ");
}

fn fake_proc() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    fs::write(root.join("uptime"), "5000.50 100.00\n").expect("uptime");
    add_proc(
        root,
        10,
        &stat_line(&StatLine {
            pid: 10,
            comm: "tmux",
            state: "S",
            parent: 1,
            group: 10,
            ticks: (150, 50),
            nice: 0,
            start: 1000,
            rss: 25,
        }),
        &["tmux", "attach", "-t", "w"],
        &["OVERBRIDGE_ROOT=/r", "HOME=/h"],
    );
    add_proc(
        root,
        11,
        &stat_line(&StatLine {
            pid: 11,
            comm: "a (b)",
            state: "Z",
            parent: 10,
            group: 10,
            ticks: (0, 0),
            nice: 5,
            start: 2000,
            rss: 0,
        }),
        &[],
        &["OVERBRIDGE_NAME=ws", "OVERBRIDGE_ROOT=/r"],
    );
    add_proc(
        root,
        12,
        &stat_line(&StatLine {
            pid: 12,
            comm: "node",
            state: "R",
            parent: 10,
            group: 12,
            ticks: (100, 0),
            nice: -3,
            start: 5_000_000,
            rss: 10,
        }),
        &["node", "x.js"],
        &[],
    );
    fs::create_dir_all(root.join("self")).expect("self");
    fs::create_dir_all(root.join("sys")).expect("sys");
    dir
}

#[test]
fn proc_info_reads_stat_cmdline_and_environ() {
    let dir = fake_proc();
    let mut infos = ProcFs::new(dir.path())
        .list_proc_info(&["OVERBRIDGE_ROOT", "OVERBRIDGE_NAME"], false)
        .expect("uptime readable");
    infos.sort_by_key(|info| info.pid);
    let tmux = infos.first().expect("tmux");
    let want = ProcInfo {
        pid: 10,
        ppid: 1,
        comm: "tmux".into(),
        command: "tmux attach -t w".into(),
        cpu_percent: 0.0,
        cpu_seconds: 2.0,
        rss_kb: 100,
        elapsed_seconds: 4990.5,
        env: [("OVERBRIDGE_ROOT".to_string(), "/r".to_string())].into(),
        cwd: None,
        proc_state: Some(("S".to_string(), 0)),
    };
    assert_eq!(tmux, &want);
    let zombie = infos.get(1).expect("zombie");
    assert_eq!(
        (
            zombie.comm.as_str(),
            zombie.command.as_str(),
            zombie.env.get("OVERBRIDGE_NAME").map(String::as_str)
        ),
        ("a (b)", "a (b)", Some("ws"))
    );
    assert_eq!(infos.get(2).map(|info| info.elapsed_seconds), Some(0.0));
}

#[test]
fn rss_uses_the_injected_page_size() {
    let dir = fake_proc();
    let infos = ProcFs::new(dir.path())
        .with_page_kb(16)
        .list_proc_info(&[], false)
        .expect("uptime readable");
    let tmux = infos.iter().find(|info| info.pid == 10).expect("tmux");
    assert_eq!(tmux.rss_kb, 400);
}

#[test]
fn procfs_lists_procs_nice_groups_and_threads() {
    let dir = fake_proc();
    let fs = ProcFs::new(dir.path());
    let mut procs = fs.list_procs();
    procs.sort_by_key(|info| info.pid);
    assert_eq!(
        procs
            .iter()
            .map(|info| (info.pid, info.state.as_str()))
            .collect::<Vec<_>>(),
        [(10, "S"), (11, "Z"), (12, "R")]
    );

    let mut env = fs.list_env_procs("OVERBRIDGE_NAME");
    env.sort_by_key(|info| info.pid);
    assert_eq!(
        env.iter()
            .map(|info| (info.pid, info.nice, info.env.as_deref()))
            .collect::<Vec<_>>(),
        [(10, 0, None), (11, 5, Some("ws")), (12, -3, None)]
    );

    assert_eq!(
        fs.group_members(10)
            .iter()
            .map(|group| group.cpu_seconds)
            .collect::<Vec<_>>(),
        [2.0]
    );
    assert_eq!(fs.thread_ids(10), [10]);
    assert_eq!(fs.thread_ids(999), [999]);
    assert_eq!(fs.read_proc(999), None);
}

struct CannedPs {
    result: PsResult,
    calls: Mutex<Vec<Vec<String>>>,
}

impl CannedPs {
    fn new(status: Option<i32>, stdout: &str) -> Self {
        Self {
            result: PsResult {
                status,
                stdout: stdout.to_string(),
            },
            calls: Mutex::new(Vec::new()),
        }
    }
}

impl PsRunner for CannedPs {
    #[expect(
        clippy::unused_async_trait_impl,
        reason = "the trait method returns a future"
    )]
    async fn run(&self, args: &[&str]) -> PsResult {
        self.calls
            .lock()
            .expect("lock")
            .push(args.iter().map(|arg| (*arg).to_string()).collect());
        self.result.clone()
    }
}

#[tokio::test]
async fn ps_fallback_lists_and_filters() {
    let ps = CannedPs::new(
        Some(0),
        "  1     0 Ss   /sbin/launchd\n 20     1 Z    /bin/sleep\n",
    );
    let procs = Procs::new(None, ps);
    assert_eq!(
        procs
            .list_procs()
            .await
            .iter()
            .map(|info| (info.pid, info.comm.as_str()))
            .collect::<Vec<_>>(),
        [(1, "launchd"), (20, "sleep")]
    );
    assert!(procs.pid_alive(1).await);
    assert_eq!(procs.thread_ids(7), [7]);
}

#[test]
fn alive_from_ps_keeps_everything_when_ps_did_not_finish() {
    let wanted = [1, 20, 30];
    let listed = PsResult {
        status: Some(0),
        stdout: "1 0 Ss launchd\n20 1 Z sleep\n".into(),
    };
    assert_eq!(alive_from_ps(&wanted, &listed), HashSet::from([1]));
    let none_listed = PsResult {
        status: Some(1),
        stdout: String::new(),
    };
    assert_eq!(alive_from_ps(&wanted, &none_listed), HashSet::new());
    assert_eq!(
        alive_from_ps(&wanted, &PsResult::failed()),
        HashSet::from([1, 20, 30])
    );
}

#[tokio::test]
async fn ps_group_and_env_lists_fail_closed_to_none() {
    let down = Procs::new(None, CannedPs::new(None, ""));
    assert_eq!(down.list_proc_info(&["A"], false).await, None);
    assert_eq!(down.list_env_procs("A").await, None);
    assert!(down.group_alive(5).await);
    assert_eq!(down.group_cpu_seconds(5).await, 0.0);

    let up = Procs::new(
        None,
        CannedPs::new(Some(0), "5 S 01:00\n5 Z 09:00\n6 S 02:00\n"),
    );
    assert!(up.group_alive(5).await);
    assert_eq!(up.group_cpu_seconds(5).await, 60.0);
    assert!(!up.group_alive(7).await);
}

#[test]
fn subagents_list_oldest_first_and_drop_leaks() {
    let dir = TempDir::new().expect("tempdir");
    fs::write(dir.path().join("b"), "Explore\n").expect("b");
    fs::write(dir.path().join("a"), "not a tool name!").expect("a");
    let started = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
    for name in ["a", "b"] {
        fs::File::options()
            .write(true)
            .open(dir.path().join(name))
            .expect("open marker")
            .set_modified(started)
            .expect("set mtime");
    }
    let now = 2_000_000.0;
    let listed = list_subagents(dir.path(), now);
    let mut got: Vec<(String, String)> = listed.into_iter().map(|sub| (sub.id, sub.kind)).collect();
    got.sort();
    assert_eq!(
        got,
        [
            ("a".to_string(), String::new()),
            ("b".to_string(), "Explore".to_string())
        ]
    );
    assert_eq!(
        list_subagents(dir.path(), 1_000_000.0 + LEAK_MS - 1.0).len(),
        2
    );
    assert_eq!(list_subagents(dir.path(), 1_000_000.0 + LEAK_MS), []);
    assert_eq!(list_subagents(&dir.path().join("missing"), now), []);
}

#[test]
fn a_cached_scan_matches_a_plain_one_and_rereads_only_a_new_process() {
    let dir = fake_proc();
    let root = dir.path();
    let fs_ = ProcFs::new(root);
    let mut cache = ProcCache::new(&ob_proc::model::PROC_ENV_NAMES, true);

    let plain = fs_
        .list_proc_info(&ob_proc::model::PROC_ENV_NAMES, false)
        .expect("scan");
    let first = fs_.list_proc_info_cached(&mut cache).expect("scan");
    assert_eq!(first, plain);

    // a rewritten environ for the same process (same start time and comm) is not read again
    fs::write(root.join("10").join("environ"), "OVERBRIDGE_NAME=other\0").expect("environ");
    let second = fs_.list_proc_info_cached(&mut cache).expect("scan");
    assert_eq!(second, plain);

    // a new start time means a new process under a reused pid: it is read again
    let stat = fs::read_to_string(root.join("10").join("stat")).expect("stat");
    let mut fields: Vec<String> = stat.split(' ').map(str::to_owned).collect();
    fields[21] = "999".to_owned();
    fs::write(root.join("10").join("stat"), fields.join(" ")).expect("stat");
    let third = fs_.list_proc_info_cached(&mut cache).expect("scan");
    let ten = third.iter().find(|pred| pred.pid == 10).expect("pid 10");
    assert_eq!(
        ten.env.get("OVERBRIDGE_NAME").map(String::as_str),
        Some("other")
    );
}
