//! Opt-in sccache for cargo checks (`check-queue.sccache`).
//!
//! The server is started by the check process, before the run gets its cgroup scope, so killing a check never
//! kills it. Its compiles run in its own process group, so the stall detector adds that group's CPU time.

use crate::cgroup;
use ob_proc::{EnvProc, GroupSample, ProcFs};
use std::collections::BTreeSet;
use std::fs::File;
use std::net::{SocketAddr, TcpStream};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const DEFAULT_PORT: u16 = 4_226;
const CONNECT_LIMIT: Duration = Duration::from_secs(1);
const START_LIMIT: Duration = Duration::from_secs(10);
/// Set by sccache in the environment of its server process.
const SERVER_MARK: &str = "SCCACHE_START_SERVER";
/// Never handed to the server, which outlives the check and its workspace.
const RUN_ONLY: [&str; 4] = ["TMPDIR", "TMUX", "CARGO_MAKEFLAGS", "MAKEFLAGS"];

/// An sccache server as a check sees it.
pub trait Server {
    /// Whether it accepts a connection from here.
    fn answers(&self) -> bool;
    fn start(&self);
}

/// Start the server only when nothing answers: on a Unix socket a second server takes over the first one's.
fn ready(server: &impl Server) -> bool {
    server.answers() || {
        server.start();
        server.answers()
    }
}

/// Whether the caller leaves the run to us: no wrapper of their own, and no incremental setting sccache refuses.
fn allowed(vars: &dyn Fn(&str) -> Option<String>) -> bool {
    let own_wrapper = ["RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER"]
        .iter()
        .any(|key| vars(key).is_some());
    let incremental = vars("CARGO_INCREMENTAL").is_some_and(|value| value != "0");

    !own_wrapper && !incremental
}

/// Whether a cargo config the run reads names a wrapper, which `RUSTC_WRAPPER` would override.
fn configured_wrapper(cwd: Option<&Path>, vars: &dyn Fn(&str) -> Option<String>) -> bool {
    let home = vars("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| vars("HOME").map(|home| Path::new(&home).join(".cargo")));

    cwd.into_iter()
        .flat_map(Path::ancestors)
        .map(|dir| dir.join(".cargo"))
        .chain(home)
        .flat_map(|dir| [dir.join("config.toml"), dir.join("config")])
        .filter_map(|file| std::fs::read_to_string(file).ok())
        .any(|text| {
            text.lines()
                .filter_map(|line| line.split('#').next())
                .any(|code| code.contains("rustc-wrapper"))
        })
}

/// What a run that uses the server gets. A server that stops answering mid-run leaves the client on plain rustc.
fn run_env(program: &str) -> Vec<(String, String)> {
    vec![
        ("RUSTC_WRAPPER".to_owned(), program.to_owned()),
        ("SCCACHE_IGNORE_SERVER_IO_ERROR".to_owned(), "1".to_owned()),
    ]
}

fn run_env_for(
    server: &impl Server,
    program: &str,
    vars: &dyn Fn(&str) -> Option<String>,
) -> Option<Vec<(String, String)>> {
    (allowed(vars) && ready(server)).then(|| run_env(program))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Address {
    Socket(PathBuf),
    Port(u16),
}

fn address(vars: &dyn Fn(&str) -> Option<String>) -> Address {
    vars("SCCACHE_SERVER_UDS").map_or_else(
        || {
            Address::Port(
                vars("SCCACHE_SERVER_PORT")
                    .and_then(|port| port.parse().ok())
                    .unwrap_or(DEFAULT_PORT),
            )
        },
        |path| Address::Socket(PathBuf::from(path)),
    )
}

struct System<'run> {
    program: &'run str,
    env: &'run [(String, String)],
    address: Address,
}

impl Server for System<'_> {
    fn answers(&self) -> bool {
        match &self.address {
            Address::Socket(path) => UnixStream::connect(path).is_ok(),
            Address::Port(port) => {
                let local = SocketAddr::from(([127, 0, 0, 1], *port));

                TcpStream::connect_timeout(&local, CONNECT_LIMIT).is_ok()
            }
        }
    }

    fn start(&self) {
        let mut command = Command::new(self.program);
        command
            .arg("--start-server")
            .envs(self.env.iter().map(|(key, value)| (key, value)))
            .current_dir("/")
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let inherited = std::env::vars_os().filter_map(|(key, _)| key.into_string().ok());
        let given = self.env.iter().map(|(key, _)| key.clone());
        for key in inherited.chain(given) {
            if key.starts_with("OVERBRIDGE_") || RUN_ONLY.contains(&key.as_str()) {
                command.env_remove(key);
            }
        }
        // an idle server that exits is restarted by the next client, inside that check's scope
        if !self
            .env
            .iter()
            .any(|(key, _)| key == "SCCACHE_IDLE_TIMEOUT")
            && std::env::var_os("SCCACHE_IDLE_TIMEOUT").is_none()
        {
            command.env("SCCACHE_IDLE_TIMEOUT", "0");
        }
        let Ok(mut child) = command.spawn() else {
            return;
        };
        if ob_spawn::wait_within(&mut child, START_LIMIT).is_none() {
            drop(child.kill());
            drop(child.wait());
        }
    }
}

/// The variables that put a run on sccache, starting its server when none answers.
///
/// `env` is the run's added environment and `vars` reads what it and the caller set. `lock` keeps two checks from
/// starting a server at once. `None` (no sccache on `PATH`, no reachable server, a wrapper the caller or a cargo
/// config sets, a forced `CARGO_INCREMENTAL`, no lock, not Linux) leaves the run as it is.
#[must_use]
pub fn prepare(
    cwd: Option<&Path>,
    env: &[(String, String)],
    vars: &dyn Fn(&str) -> Option<String>,
    lock: &Path,
) -> Option<Vec<(String, String)>> {
    if !cfg!(target_os = "linux") || configured_wrapper(cwd, vars) {
        return None;
    }
    let found = cgroup::resolved(&["sccache".to_owned()], cwd, env)?;
    let program = found.first()?;
    let server = System {
        program,
        env,
        address: address(vars),
    };
    let held = File::create(lock).ok()?;
    held.lock().ok()?;

    run_env_for(&server, program, vars)
}

fn group_cpu_ms(servers: &[EnvProc], samples: &[GroupSample]) -> u64 {
    let pids: BTreeSet<u32> = servers
        .iter()
        .filter(|proc| proc.env.as_deref() == Some("1") && proc.comm == "sccache")
        .map(|proc| proc.pid)
        .collect();
    let groups: BTreeSet<u32> = samples
        .iter()
        .filter(|sample| pids.contains(&sample.pid))
        .map(|sample| sample.pgid)
        .collect();
    let seconds: f64 = samples
        .iter()
        .filter(|sample| groups.contains(&sample.pgid))
        .map(|sample| sample.cpu_seconds)
        .sum();

    Duration::try_from_secs_f64(seconds)
        .ok()
        .and_then(|total| u64::try_from(total.as_millis()).ok())
        .unwrap_or(0)
}

/// CPU milliseconds of every live sccache server and the compiles in its process group; 0 without `/proc`.
#[must_use]
pub fn server_cpu_ms() -> u64 {
    ProcFs::system().map_or(0, |proc_fs| {
        group_cpu_ms(
            &proc_fs.list_env_procs(SERVER_MARK),
            &proc_fs.group_samples(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{Address, Server, address, group_cpu_ms, run_env_for};
    use ob_proc::{EnvProc, GroupSample};
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::cell::Cell;
    use std::path::PathBuf;

    struct Fake {
        up: Cell<bool>,
        starts: bool,
        started: Cell<u32>,
    }

    impl Server for Fake {
        fn answers(&self) -> bool {
            self.up.get()
        }

        fn start(&self) {
            self.started.set(self.started.get().saturating_add(1));
            self.up.set(self.starts);
        }
    }

    fn vars<'a>(set: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        |key| {
            set.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[rstest]
    #[case::running(true, false, &[], true, 0)]
    #[case::started(false, true, &[], true, 1)]
    #[case::unreachable(false, false, &[], false, 1)]
    #[case::incremental_off(true, true, &[("CARGO_INCREMENTAL", "0")], true, 0)]
    #[case::incremental_forced(true, true, &[("CARGO_INCREMENTAL", "1")], false, 0)]
    #[case::own_wrapper(false, true, &[("RUSTC_WRAPPER", "")], false, 0)]
    #[case::own_cargo_wrapper(false, true, &[("CARGO_BUILD_RUSTC_WRAPPER", "w")], false, 0)]
    fn a_run_uses_sccache_only_with_a_server_and_no_setting_of_its_own(
        #[case] up: bool,
        #[case] starts: bool,
        #[case] set: &[(&str, &str)],
        #[case] wrapped: bool,
        #[case] started: u32,
    ) {
        let server = Fake {
            up: Cell::new(up),
            starts,
            started: Cell::new(0),
        };
        let env = run_env_for(&server, "/bin/sccache", &vars(set));
        let expected = wrapped.then(|| {
            vec![
                ("RUSTC_WRAPPER".to_owned(), "/bin/sccache".to_owned()),
                ("SCCACHE_IGNORE_SERVER_IO_ERROR".to_owned(), "1".to_owned()),
            ]
        });

        assert_eq!((env, server.started.get()), (expected, started));
    }

    #[rstest]
    #[case::default(&[], Address::Port(4_226))]
    #[case::port(&[("SCCACHE_SERVER_PORT", "5000")], Address::Port(5_000))]
    #[case::socket(&[("SCCACHE_SERVER_UDS", "/s")], Address::Socket(PathBuf::from("/s")))]
    fn the_server_is_looked_for_where_sccache_listens(
        #[case] set: &[(&str, &str)],
        #[case] expected: Address,
    ) {
        assert_eq!(address(&vars(set)), expected);
    }

    #[test]
    fn a_run_without_sccache_on_its_path_is_left_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = ("PATH".to_owned(), dir.path().to_string_lossy().into_owned());
        let lock = dir.path().join("lock");

        assert_eq!(
            super::prepare(Some(dir.path()), &[path], &vars(&[]), &lock),
            None
        );
    }

    #[rstest]
    #[case::repo("repo/.cargo/config.toml", "[build]\nrustc-wrapper = \"w\"", true)]
    #[case::home("home/config", "build.rustc-wrapper = \"w\"", true)]
    #[case::inline("repo/.cargo/config.toml", "build = { rustc-wrapper = \"w\" }", true)]
    #[case::commented("repo/.cargo/config.toml", "# rustc-wrapper = \"w\"", false)]
    fn a_wrapper_set_in_cargo_config_is_kept(
        #[case] file: &str,
        #[case] text: &str,
        #[case] expected: bool,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(file);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(&path, text).expect("config");
        let home = dir.path().join("home").to_string_lossy().into_owned();
        let set = [("CARGO_HOME", home.as_str())];
        let cwd = dir.path().join("repo/crate");

        assert_eq!(super::configured_wrapper(Some(&cwd), &vars(&set)), expected);
    }

    #[test]
    fn only_the_server_group_is_counted() {
        let server = |pid, comm: &str, env: Option<&str>| EnvProc {
            pid,
            ppid: 1,
            comm: comm.to_owned(),
            state: "S".to_owned(),
            nice: 0,
            env: env.map(str::to_owned),
        };
        let sample = |pid, pgid, cpu_seconds| GroupSample {
            pid,
            pgid,
            rss_kb: 0,
            cpu_seconds,
        };
        // pid 10 is the server, 11 its rustc; 20 is a client in a check's group
        let servers = [
            server(10, "sccache", Some("1")),
            server(11, "rustc", Some("1")),
            server(20, "sccache", None),
        ];
        let samples = [sample(10, 9, 1.0), sample(11, 9, 2.5), sample(20, 20, 7.0)];

        assert_eq!(group_cpu_ms(&servers, &samples), 3_500);
    }
}
