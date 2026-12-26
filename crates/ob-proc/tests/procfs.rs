use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

use ob_proc::model::ProcInfo;
use ob_proc::ps;
use ob_proc::read::alive_from_ps;
use ob_proc::subagents;
use ob_proc::{ProcCache, ProcFs, Procs};
use pretty_assertions::assert_eq;
use tempfile::TempDir;

/// state, ppid, pgrp, utime (11), stime (12), nice (16), starttime (19), rss pages (21).
struct Stat<'a> {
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

impl Stat<'_> {
    fn line(&self) -> String {
        let Self {
            pid,
            comm,
            state,
            parent,
            group,
            ticks: (user, system),
            nice,
            start,
            rss,
        } = self;
        format!(
            "{pid} ({comm}) {state} {parent} {group} 0 0 0 0 0 0 0 0 {user} {system} 0 0 20 {nice} 1 0 {start} 0 {rss} 0\n"
        )
    }
}

// Six hours: a marker this old is a leaked one.
const LEAK_MS: f64 = 21_600_000.0;

/// As /proc writes cmdline and environ.
fn nul_terminated(args: &[&str]) -> String {
    let mut out = String::new();
    for arg in args {
        out.push_str(arg);
        out.push('\0');
    }
    out
}

fn add_proc(
    root: &Path,
    pid: u32,
    stat: &str,
    cmdline: &[&str],
    environ: &[&str],
) -> io::Result<()> {
    let dir = root.join(pid.to_string());
    fs::create_dir_all(dir.join("task").join(pid.to_string()))?;
    fs::write(dir.join("stat"), stat)?;
    fs::write(dir.join("cmdline"), nul_terminated(cmdline))?;
    fs::write(dir.join("environ"), nul_terminated(environ))
}

fn fake_proc() -> io::Result<TempDir> {
    let dir = TempDir::new()?;
    let root = dir.path();
    fs::write(root.join("uptime"), "5000.50 100.00\n")?;
    add_proc(
        root,
        10,
        &Stat {
            pid: 10,
            comm: "tmux",
            state: "S",
            parent: 1,
            group: 10,
            ticks: (150, 50),
            nice: 0,
            start: 1000,
            rss: 25,
        }
        .line(),
        &["tmux", "attach", "-t", "w"],
        &["OVERBRIDGE_ROOT=/r", "HOME=/h"],
    )?;
    add_proc(
        root,
        11,
        &Stat {
            pid: 11,
            comm: "a (b)",
            state: "Z",
            parent: 10,
            group: 10,
            ticks: (0, 0),
            nice: 5,
            start: 2000,
            rss: 0,
        }
        .line(),
        &[],
        &["OVERBRIDGE_NAME=ws", "OVERBRIDGE_ROOT=/r"],
    )?;
    add_proc(
        root,
        12,
        &Stat {
            pid: 12,
            comm: "node",
            state: "R",
            parent: 10,
            group: 12,
            ticks: (100, 0),
            nice: -3,
            start: 5_000_000,
            rss: 10,
        }
        .line(),
        &["node", "x.js"],
        &[],
    )?;
    fs::create_dir_all(root.join("self"))?;
    fs::create_dir_all(root.join("sys"))?;
    Ok(dir)
}

#[test]
fn proc_info_reads_stat_cmdline_and_environ() {
    let dir = fake_proc().expect("fake proc");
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
        env: [("OVERBRIDGE_ROOT".to_owned(), "/r".to_owned())].into(),
        cwd: None,
        proc_state: Some(("S".to_owned(), 0)),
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
fn a_cwd_scan_drops_exited_and_exiting_processes_only() {
    let dir = TempDir::new().expect("temp dir");
    fs::write(dir.path().join("uptime"), "5000.50 100.00\n").expect("uptime");
    let exiting = " 0 0 0 4 ";

    for (pid, state, flags) in [
        (20, "S", " 0 0 0 0 "),
        (21, "Z", " 0 0 0 0 "),
        (22, "R", exiting),
    ] {
        let stat = Stat {
            pid,
            comm: "git",
            state,
            parent: 1,
            group: pid,
            ticks: (0, 0),
            nice: 0,
            start: 1000,
            rss: 0,
        }
        .line()
        .replacen(" 0 0 0 0 ", flags, 1);
        add_proc(dir.path(), pid, &stat, &[], &[]).expect("fake proc");
    }

    let infos = ProcFs::new(dir.path())
        .list_proc_info(&[], true)
        .expect("uptime readable");

    assert_eq!(infos.iter().map(|info| info.pid).collect::<Vec<_>>(), [20]);
}

#[test]
fn rss_uses_the_injected_page_size() {
    let dir = fake_proc().expect("fake proc");
    let infos = ProcFs::new(dir.path())
        .with_page_kb(16)
        .list_proc_info(&[], false)
        .expect("uptime readable");
    let tmux = infos.iter().find(|info| info.pid == 10).expect("tmux");
    assert_eq!(tmux.rss_kb, 400);
}

#[test]
fn procfs_lists_procs_nice_groups_and_threads() {
    let dir = fake_proc().expect("fake proc");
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
    result: ps::Output,
}

impl CannedPs {
    fn new(status: Option<i32>, stdout: &str) -> Self {
        Self {
            result: ps::Output {
                status,
                stdout: stdout.to_owned(),
            },
        }
    }
}

impl ps::Runner for CannedPs {
    fn run(&self, _args: &[&str]) -> impl Future<Output = ps::Output> + Send {
        std::future::ready(self.result.clone())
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
    let listed = ps::Output {
        status: Some(0),
        stdout: "1 0 Ss launchd\n20 1 Z sleep\n".into(),
    };
    assert_eq!(alive_from_ps(&wanted, &listed), HashSet::from([1]));
    let none_listed = ps::Output {
        status: Some(1),
        stdout: String::new(),
    };
    assert_eq!(alive_from_ps(&wanted, &none_listed), HashSet::new());
    assert_eq!(
        alive_from_ps(&wanted, &ps::Output::failed()),
        HashSet::from([1, 20, 30])
    );
}

#[tokio::test]
async fn ps_group_and_env_lists_fail_closed_to_none() {
    let down = Procs::new(None, CannedPs::new(None, ""));
    assert_eq!(down.list_proc_info(&["A"], false).await, None);
    assert_eq!(down.list_env_procs("A").await, None);
    assert!(down.group_alive(5).await);
    assert!(
        down.group_cpu_seconds(5).await.abs() < f64::EPSILON,
        "no cpu when ps is down"
    );

    let up = Procs::new(
        None,
        CannedPs::new(Some(0), "5 S 01:00\n5 Z 09:00\n6 S 02:00\n"),
    );
    assert!(up.group_alive(5).await);
    assert!(
        (up.group_cpu_seconds(5).await - 60.0).abs() < f64::EPSILON,
        "one minute of cpu"
    );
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
    let listed = subagents::list(dir.path(), now);
    let mut got: Vec<(String, String)> = listed.into_iter().map(|sub| (sub.id, sub.kind)).collect();
    got.sort();
    assert_eq!(
        got,
        [
            ("a".to_owned(), String::new()),
            ("b".to_owned(), "Explore".to_owned())
        ]
    );
    assert_eq!(
        subagents::list(dir.path(), 1_000_000.0 + LEAK_MS - 1.0).len(),
        2
    );
    assert_eq!(subagents::list(dir.path(), 1_000_000.0 + LEAK_MS), []);
    assert_eq!(subagents::list(&dir.path().join("missing"), now), []);
}

#[test]
fn a_cached_scan_matches_a_plain_one_and_rereads_only_a_new_process() {
    let dir = fake_proc().expect("fake proc");
    let root = dir.path();
    let fs_ = ProcFs::new(root);
    let mut cache = ProcCache::new(&ob_proc::model::PROC_ENV_NAMES, true);

    let plain = fs_
        .list_proc_info(&ob_proc::model::PROC_ENV_NAMES, false)
        .expect("scan");
    let first = fs_.list_proc_info_cached(&mut cache).expect("scan");
    assert_eq!(first, plain);

    // same start time and comm: not read again
    fs::write(root.join("10").join("environ"), "OVERBRIDGE_NAME=other\0").expect("environ");
    let second = fs_.list_proc_info_cached(&mut cache).expect("scan");
    assert_eq!(second, plain);

    // a new start time means a reused pid: read again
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

#[test]
fn a_group_sample_line_reads_memory_and_skips_zombies() {
    let lines = [
        "  101   100 S    2048 00:01:02",
        "  102   100 Z       0 00:00:01",
        "  103   100 S    bad  00:00:01",
    ];

    assert_eq!(
        lines.map(ob_proc::parse::group_sample_line),
        [
            Some(ob_proc::GroupSample {
                pid: 101,
                pgid: 100,
                rss_kb: 2048,
                cpu_seconds: 62.0,
            }),
            None,
            None,
        ]
    );
}

#[test]
fn a_group_sample_from_stat_counts_resident_pages() {
    let stat = "11 (no de) S 1 10 10 0 -1 0 0 0 0 0 150 50 0 0 20 0 1 0 500 1000000 300 0";

    assert_eq!(
        ob_proc::parse::group_sample_stat(11, stat, 4),
        Some(ob_proc::GroupSample {
            pid: 11,
            pgid: 10,
            rss_kb: 1200,
            cpu_seconds: 2.0,
        })
    );
}
