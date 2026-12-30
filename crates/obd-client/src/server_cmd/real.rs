//! The process side of [`super::run`]: the daemon's socket, its pid file, signals and a detached start.

use std::io::Write;
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ob_daemon_proto::files::meta_dir;
use ob_fs::liveness::pid_alive;
use ob_fs::{Pace as _, SystemPace};
use rustix::process::{Pid, Signal, kill_process};
use serde_json::Value;

use super::{Clock, Control, Marks, Probe, Refusal, ensure, obd_command, run};
use crate::{CallOptions, Client, Handshake, clear_start_error, note_start_error, start_error};

const STATUS_TIMEOUT: Duration = Duration::from_secs(3);
/// A server that ends later than this had started.
const START_WINDOW: Duration = Duration::from_secs(10);

/// What to record when a server ended `ran_for` after its launch: nothing once it had started, or when `server stop` ended it.
fn start_failure(program: &str, status: ExitStatus, ran_for: Duration) -> Option<String> {
    let stopped = [Signal::TERM, Signal::INT]
        .iter()
        .any(|signal| status.signal() == Some(signal.as_raw()));

    (ran_for < START_WINDOW && !status.success() && !stopped)
        .then(|| format!("{program} ended with {status}"))
}

/// The obd binary: `$OVERBRIDGE_OBD_BIN`, else `obd` on the PATH.
fn obd_binary(var: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if let Some(bin) = var("OVERBRIDGE_OBD_BIN").filter(|bin| !bin.is_empty()) {
        return Some(bin);
    }
    ob_spawn::find_program("obd", var("PATH")?).map(|found| found.to_string_lossy().into_owned())
}

/// What runs `overbridge` again: `$OVERBRIDGE_SELF` split on spaces, else this binary.
fn self_command(var: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    var("OVERBRIDGE_SELF")
        .filter(|text| !text.is_empty())
        .map_or_else(
            || {
                std::env::current_exe().map_or_else(
                    |_| Vec::new(),
                    |exe| vec![exe.to_string_lossy().into_owned()],
                )
            },
            |text| text.split(' ').map(str::to_owned).collect(),
        )
}

struct Process {
    client: Client,
    meta: PathBuf,
    obd: Option<String>,
    self_cmd: Vec<String>,
    /// The version and build time obd names itself by, from this process's own environment.
    identity: Vec<(&'static str, String)>,
}

fn proc_root() -> Option<&'static Path> {
    Path::new("/proc/self")
        .exists()
        .then_some(Path::new("/proc"))
}

/// `<proc>/<pid>/<name>`, or `ps` where there is no `/proc`. A pid `/proc` does not hold is gone, so asking `ps`
/// about it would only cost a spawn.
fn proc_or_ps<T>(
    proc: Option<&Path>,
    pid: u32,
    name: &str,
    parse: impl FnOnce(Vec<u8>) -> T,
    ps: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match proc {
        Some(root) => std::fs::read(root.join(pid.to_string()).join(name))
            .ok()
            .map(parse),
        None => ps(),
    }
}

fn pid_of(pid: u32) -> Option<Pid> {
    Pid::from_raw(i32::try_from(pid).ok()?)
}

impl Process {
    fn signal(pid: u32, signal: Signal) {
        if let Some(target) = pid_of(pid) {
            // gone between the look and the signal, or not ours to signal: nothing more to do
            let _sent = kill_process(target, signal).is_ok();
        }
    }
}

impl Probe for Process {
    fn status(&self) -> Option<Value> {
        let reply = self.client.call(
            "GET",
            "/status",
            &CallOptions {
                timeout: Some(STATUS_TIMEOUT),
                body: None,
            },
        )?;

        (reply.status == 200)
            .then(|| serde_json::from_str(&reply.body).ok())
            .flatten()
    }

    fn pid_file(&self) -> Option<u32> {
        std::fs::read_to_string(self.meta.join("server.pid"))
            .ok()?
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|pid| *pid > 0)
    }

    fn alive(&self, pid: u32) -> bool {
        pid_alive(pid)
    }

    fn client_version(&self) -> String {
        self.identity
            .iter()
            .find(|(name, _)| *name == "OVERBRIDGE_VERSION")
            .map_or_else(|| "dev".to_owned(), |(_, value)| value.clone())
    }

    fn serves(&self, pid: u32) -> bool {
        let nul = |bytes: Vec<u8>| {
            bytes
                .split(|byte| *byte == 0)
                .filter(|word| !word.is_empty())
                .map(|word| String::from_utf8_lossy(word).into_owned())
                .collect::<Vec<_>>()
        };
        let argv = proc_or_ps(proc_root(), pid, "cmdline", nul, || {
            let shown = Command::new("ps")
                .args(["-p", &pid.to_string(), "-o", "args="])
                .output()
                .ok()?;

            Some(
                String::from_utf8_lossy(&shown.stdout)
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect(),
            )
        })
        .unwrap_or_default();
        let environ =
            std::fs::read(format!("/proc/{pid}/environ")).map_or_else(|_| Vec::new(), nul);

        serves_root(&argv, &environ, &self.meta)
    }

    fn comm(&self, pid: u32) -> Option<String> {
        let trimmed = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();

        proc_or_ps(
            proc_root(),
            pid,
            "comm",
            |bytes| trimmed(&bytes),
            || {
                let shown = Command::new("ps")
                    .args(["-p", &pid.to_string(), "-o", "comm="])
                    .output()
                    .ok()?;

                shown.status.success().then(|| trimmed(&shown.stdout))
            },
        )
    }
}

/// Whether these words run obd's server, and not a holder, for the root that owns `meta`. An unset root is taken as ours.
fn serves_root(argv: &[String], environ: &[String], meta: &Path) -> bool {
    let obd = argv.iter().any(|word| {
        Path::new(word)
            .file_name()
            .is_some_and(|name| name.to_string_lossy().contains("obd"))
    });
    let root = environ
        .iter()
        .find_map(|entry| entry.strip_prefix("OVERBRIDGE_ROOT="))
        .filter(|root| !root.is_empty());

    obd && argv.last().is_some_and(|word| word == "serve")
        && root.is_none_or(|root| Path::new(root).join(".overbridge") == meta)
}

impl Clock for Process {
    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            })
    }

    fn sleep_ms(&self, ms: u64) {
        SystemPace.pause(Duration::from_millis(ms));
    }
}

impl Marks for Process {
    fn mark_stopping(&self, pid: u32) {
        let _written = std::fs::write(self.meta.join("server.stopping"), pid.to_string()).is_ok();
    }

    fn clear_stopping(&self) {
        let _removed = std::fs::remove_file(self.meta.join("server.stopping")).is_ok();
    }

    fn start_error(&self) -> Option<String> {
        start_error(&self.meta)
    }

    fn clear_files(&self) {
        let _pid = std::fs::remove_file(self.meta.join("server.pid")).is_ok();
        let _sock = std::fs::remove_file(self.client.sock()).is_ok();
    }
}

impl Control for Process {
    fn terminate(&self, pid: u32) {
        Self::signal(pid, Signal::TERM);
    }

    fn kill(&self, pid: u32) {
        Self::signal(pid, Signal::KILL);
    }

    fn spawn(&self) -> bool {
        clear_start_error(&self.meta);
        let Some(bin) = &self.obd else {
            note_start_error(&self.meta, &Refusal::NoObd.to_string());
            return false;
        };
        let cmd = obd_command(bin, &self.self_cmd);
        let Some((program, args)) = cmd.split_first() else {
            return false;
        };
        let mut item = Command::new(program);

        // a blank workspace name: the CPU priority pass must never count the server as a workspace's
        ob_spawn::scrub_command(&mut item)
            .args(args)
            .envs(self.identity.iter().map(|(name, value)| (*name, value)))
            .env("OVERBRIDGE_NAME", "")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        if let Some(home) = std::env::var_os("HOME") {
            item.current_dir(home);
        }

        let (meta, program) = (self.meta.clone(), program.clone());
        let launched = Instant::now();

        item.spawn()
            .inspect_err(|err| note_start_error(&self.meta, &format!("{program}: {err}")))
            .is_ok_and(|mut child| {
                // reaped when it exits, so this process never leaves a zombie
                std::thread::spawn(move || {
                    child
                        .wait()
                        .ok()
                        .and_then(|status| start_failure(&program, status, launched.elapsed()))
                        .inspect(|why| note_start_error(&meta, why));
                });
                true
            })
    }
}

fn process(var: &dyn Fn(&str) -> Option<String>) -> Process {
    // no version header: a server of another version still answers, and this look must never make it drain
    let mut client = Client::from_env(
        var,
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        Vec::new(),
        SystemTime::now(),
    );
    // obd names itself `dev` without these, and every versioned client would then get a 409
    let mut identity = vec![("OVERBRIDGE_VERSION", client.id.version.clone())];

    if let Some(build) = client.id.build_time {
        identity.push(("OVERBRIDGE_BUILD_TIME", build.to_string()));
    }
    client.id.version = String::new();
    client.id.build_time = None;

    Process {
        identity,
        meta: meta_dir(&client.root),
        obd: obd_binary(var),
        self_cmd: self_command(var),
        client,
    }
}

/// `overbridge server <action>` on this machine: the exit code, or the message to print as `overbridge: <message>`.
///
/// # Errors
/// [`Refusal::ServerUsage`] for an unknown action.
pub fn server(args: &[&str], out: &mut dyn Write) -> Result<i32, Refusal> {
    let host = process(&|name| std::env::var(name).ok());

    run(&host, args, out)
}

/// Before a window opens: have a server of this build answering, starting or replacing one as needed. Nothing is done
/// while the server is disabled.
///
/// # Errors
/// Why no server this build can talk to is answering.
pub fn ensure_server(out: &mut dyn Write) -> Result<(), String> {
    let var = |name: &str| std::env::var(name).ok();
    let client = Client::from_env(
        var,
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        Vec::new(),
        SystemTime::now(),
    );

    if client.disabled {
        return Ok(());
    }

    let host = process(&var);
    let verdict = client.handshake();
    ensure(&host, &client.id, &verdict, out)?;

    // a server that answered only after the wait still has its version to check
    match (verdict, client.handshake()) {
        (Handshake::NoHello, Handshake::NoHello) => Ok(()),
        (Handshake::NoHello, again) => ensure(&host, &client.id, &again, out),
        _ => Ok(()),
    }
}

/// `overbridge serve`: run obd in the foreground with this process's stdio; its exit code.
///
/// # Errors
/// A word after `serve`, no obd to run, or obd that cannot start.
pub fn serve(args: &[&str]) -> Result<i32, Refusal> {
    if !args.is_empty() {
        return Err(Refusal::ServeUsage);
    }
    let host = process(&|name| std::env::var(name).ok());
    let refused = |why: Refusal| {
        note_start_error(&host.meta, &why.to_string());
        why
    };
    let bin = host.obd.as_deref().ok_or_else(|| refused(Refusal::NoObd))?;
    let cmd = obd_command(bin, &host.self_cmd);
    let (program, rest) = cmd.split_first().ok_or(Refusal::NoObd)?;
    let mut command = Command::new(program);
    clear_start_error(&host.meta);
    let launched = Instant::now();
    let status = ob_spawn::scrub_command(&mut command)
        .args(rest)
        .envs(host.identity.iter().map(|(name, value)| (*name, value)))
        .status()
        .map_err(|err| refused(Refusal::Spawn(format!("{program}: {err}"))))?;
    if let Some(why) = start_failure(program, status, launched.elapsed()) {
        note_start_error(&host.meta, &why);
    }

    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ps_is_asked_only_where_there_is_no_proc() {
        let proc = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(proc.path().join("7")).unwrap();
        std::fs::write(proc.path().join("7/comm"), "obd").unwrap();
        let from_ps = || Some(b"ps".to_vec());

        for (root, pid, found) in [
            (Some(proc.path()), 7, Some("obd")),
            // gone: nothing to ask `ps` about
            (Some(proc.path()), 8, None),
            (None, 8, Some("ps")),
        ] {
            let got = proc_or_ps(root, pid, "comm", |bytes| bytes, from_ps);

            assert_eq!(got.as_deref(), found.map(str::as_bytes), "pid {pid}");
        }
    }

    #[test]
    fn only_an_early_unrequested_end_is_a_start_failure() {
        // raw wait statuses: an exit code sits in the high byte, a signal in the low one
        let early = Duration::from_secs(1);
        for (raw, ran_for, recorded) in [
            (0, early, false),
            (1 << 8, early, true),
            (6, early, true),
            (9, early, true),
            (15, early, false),
            (2, early, false),
            (9, Duration::from_secs(60), false),
        ] {
            let got = start_failure("obd", ExitStatus::from_raw(raw), ran_for);
            assert_eq!(got.is_some(), recorded, "status {raw} after {ran_for:?}");
        }
    }

    #[test]
    fn only_this_roots_server_may_be_stopped_unasked() {
        let cases: [(&str, &str, bool); 6] = [
            ("/bin/obd --stem server serve", "OVERBRIDGE_ROOT=/w", true),
            ("sh /bin/obd serve", "HOME=/h", true),
            (
                "/bin/obd --stem server serve",
                "OVERBRIDGE_ROOT=/other",
                false,
            ),
            ("/bin/obd hold agent-x", "OVERBRIDGE_ROOT=/w", false),
            ("node serve", "OVERBRIDGE_ROOT=/w", false),
            ("bun run dev", "", false),
        ];

        for (argv, entry, ours) in cases {
            let words: Vec<String> = argv.split(' ').map(str::to_owned).collect();

            assert_eq!(
                serves_root(&words, &[entry.to_owned()], Path::new("/w/.overbridge")),
                ours,
                "{argv} {entry}"
            );
        }
    }
}
