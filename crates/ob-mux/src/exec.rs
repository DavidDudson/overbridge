use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write as _};
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use ob_spawn::wait_within;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outcome {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Outcome {
    #[must_use]
    pub fn success(stdout: &str) -> Self {
        Self {
            ok: true,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        }
    }

    #[must_use]
    pub fn failure(stderr: &str) -> Self {
        Self {
            ok: false,
            stdout: String::new(),
            stderr: stderr.to_owned(),
        }
    }
}

/// Tests pass a fake to see the calls without a session.
pub trait Exec {
    fn run(&self, cmd: &[String]) -> Outcome;

    /// Runs on the user's terminal until it ends and returns the exit code; without a terminal a failure is 1.
    fn attach(&self, cmd: &[String]) -> i32 {
        i32::from(!self.run(cmd).ok)
    }
}

/// Runs a child with a time limit.
///
/// A missing binary or a timeout reads as a failed call, the same as running outside a session.
#[derive(Debug, Clone, Copy)]
pub struct System {
    pub timeout: Duration,
}

impl Default for System {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(5),
        }
    }
}

/// The `TMUX_TMPDIR` a process with neither `TMUX` nor `TMUX_TMPDIR` needs to reach the user's server: the
/// runtime folder, when a server listens there and none does under `fallback`. A daemon started from the desktop
/// has neither, and tmux would then look only under `fallback`.
fn socket_dir(var: &dyn Fn(&str) -> Option<OsString>, fallback: &Path) -> Option<PathBuf> {
    let set = |name| var(name).filter(|value| !value.is_empty());

    if set("TMUX").or_else(|| set("TMUX_TMPDIR")).is_some() {
        return None;
    }
    let dir = PathBuf::from(set("XDG_RUNTIME_DIR")?);
    let user = fs::metadata(&dir).ok()?.uid();

    let listens = |root: &Path| {
        UnixStream::connect(root.join(format!("tmux-{user}/default"))).is_ok()
    };

    (!listens(fallback) && listens(&dir)).then_some(dir)
}

/// `program` as a child, pointed at the user's tmux server.
fn child(program: &str) -> Command {
    let mut command = Command::new(program);

    if program == "tmux"
        && let Some(dir) = socket_dir(&|name| std::env::var_os(name), Path::new("/tmp"))
    {
        command.env("TMUX_TMPDIR", dir);
    }

    command
}

fn drain(mut pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        // a read error leaves what arrived so far, which is all a failed call needs
        pipe.read_to_end(&mut buf).unwrap_or_default();
        String::from_utf8_lossy(&buf).into_owned()
    })
}

impl Exec for System {
    /// No time limit: the user ends it.
    fn attach(&self, cmd: &[String]) -> i32 {
        let Some((program, args)) = cmd.split_first() else {
            return 1;
        };

        let mut command = child(program);

        match ob_spawn::scrub_command(&mut command).args(args).status() {
            // a child ended by a signal exits as a shell reports it
            Ok(status) => status
                .code()
                .or_else(|| status.signal().map(|signal| signal.saturating_add(128)))
                .unwrap_or(1),
            Err(fault) => {
                drop(writeln!(
                    std::io::stderr(),
                    "overbridge: could not run {program}: {fault}"
                ));

                1
            }
        }
    }

    fn run(&self, cmd: &[String]) -> Outcome {
        let Some((program, args)) = cmd.split_first() else {
            return Outcome::failure("empty command");
        };

        let mut command = child(program);
        let Ok(mut child) = ob_spawn::scrub_command(&mut command)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        else {
            return Outcome::failure("");
        };

        let out = child.stdout.take().map(drain);
        let err = child.stderr.take().map(drain);
        let status = wait_within(&mut child, self.timeout);

        let stdout = out
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        let stderr = err
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();

        let ok = status.is_some_and(|status| status.success());
        ob_meter::gh::spawned(program, args, ok, &stderr);

        Outcome { ok, stdout, stderr }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::os::unix::net::UnixListener;
    use std::time::Instant;

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_owned()).collect()
    }

    #[test]
    fn captures_output_and_status() {
        let exec = System::default();
        assert_eq!(
            exec.run(&argv(&["sh", "-c", "printf out; printf err >&2"])),
            Outcome {
                ok: true,
                stdout: "out".to_owned(),
                stderr: "err".to_owned()
            }
        );
        assert!(!exec.run(&argv(&["sh", "-c", "exit 3"])).ok);
    }

    #[rstest]
    #[case::desktop_daemon(&[], true, false, true)]
    #[case::inside_tmux(&[("TMUX", "/s,1,0")], true, false, false)]
    #[case::own_socket_folder(&[("TMUX_TMPDIR", "/x")], true, false, false)]
    #[case::no_server_there(&[], false, false, false)]
    #[case::server_under_the_fallback(&[], true, true, false)]
    fn a_process_without_a_tmux_variable_is_pointed_at_the_runtime_server(
        #[case] env: &[(&str, &str)],
        #[case] listening: bool,
        #[case] also_fallback: bool,
        #[case] pointed: bool,
    ) {
        // a socket path has a short limit
        let runtime = tempfile::tempdir_in("/tmp").unwrap();
        let fallback = tempfile::tempdir_in("/tmp").unwrap();
        let user = fs::metadata(runtime.path()).unwrap().uid();
        let serve = |root: &Path| {
            let sockets = root.join(format!("tmux-{user}"));
            fs::create_dir_all(&sockets).unwrap();
            UnixListener::bind(sockets.join("default")).unwrap()
        };
        let _runtime = listening.then(|| serve(runtime.path()));
        let _fallback = also_fallback.then(|| serve(fallback.path()));
        let var = |name: &str| {
            if name == "XDG_RUNTIME_DIR" {
                return Some(runtime.path().into());
            }
            env.iter()
                .find(|(set, _)| *set == name)
                .map(|(_, value)| OsString::from(value))
        };

        assert_eq!(
            socket_dir(&var, fallback.path()),
            pointed.then(|| runtime.path().to_path_buf())
        );
    }

    #[test]
    fn a_missing_binary_is_a_failed_call() {
        assert_eq!(
            System::default().run(&argv(&["/nonexistent/ob-mux-test"])),
            Outcome::failure("")
        );
        assert_eq!(
            System::default().run(&[]),
            Outcome::failure("empty command")
        );
    }

    #[test]
    fn a_slow_command_is_stopped_at_the_limit() {
        let exec = System {
            timeout: Duration::from_millis(50),
        };
        let started = Instant::now();
        assert!(!exec.run(&argv(&["sleep", "5"])).ok);
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "the limit stops the child"
        );
    }
}
