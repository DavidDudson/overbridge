//! `overbridge agent-exec <ws> -- <cmd>`: become `cmd`, as the only process running `ws`'s agent.
//!
//! The lock is a POSIX record lock: it stays with this process across `exec`, is not inherited by the children the agent forks,
//! and goes when the agent does, whoever started it and whether or not that parent is still there. An agent started without it
//! (an older build, a `claude` typed by hand) is found in Claude's own registry of live sessions.

use std::fs::{File, OpenOptions};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::fs::{FlockOperation, fcntl_lock};
use rustix::io::{Errno, FdFlags, fcntl_setfd};
use serde_json::Value;

use crate::Ctx;
use crate::failure::Failure;

const USAGE: &str = "usage: overbridge agent-exec <name> -- <command> [args]";
const POLL: Duration = Duration::from_millis(500);

/// The conversation a command line resumes.
#[derive(Debug, PartialEq, Eq)]
enum Resumes<'args> {
    Nothing,
    /// `--continue`: the latest one of the folder.
    Latest,
    Session(&'args str),
}

/// The agent's own words in `words`, and the folder a dev shell moves to before it starts the agent. A shell wrapper has flags of
/// its own (`sh -c`), so only what follows `claude` says what is resumed.
fn agent_words<'words, 'args>(
    words: &'words [&'args str],
) -> (&'words [&'args str], Option<&'args str>) {
    // past the shell's folder, which may itself be named `claude`
    let from = words
        .iter()
        .position(|word| *word == "overbridge-shell")
        .map_or(0, |shell| shell.saturating_add(2));
    let Some(at) = words
        .iter()
        .enumerate()
        .skip(from)
        .find(|(_, word)| Path::new(word).file_name() == Some("claude".as_ref()))
        .map(|(at, _)| at)
    else {
        return (words.get(1..).unwrap_or_default(), None);
    };
    let moved = match words.get(..at) {
        Some([.., "overbridge-shell", folder]) => Some(*folder),
        _ => None,
    };

    (words.get(at.saturating_add(1)..).unwrap_or_default(), moved)
}

fn resumes<'args>(args: &[&'args str]) -> Resumes<'args> {
    let mut words = args.iter().take_while(|word| **word != "--");

    while let Some(word) = words.next() {
        match *word {
            "--continue" | "-c" => return Resumes::Latest,
            "--resume" | "-r" => {
                return words
                    .next()
                    .map_or(Resumes::Nothing, |id| Resumes::Session(id));
            }
            _ => {}
        }
    }

    Resumes::Nothing
}

/// The pid of a registry `entry` that runs the conversation `wanted` would open in `cwd`.
fn holder_of(entry: &Value, wanted: &Resumes<'_>, cwd: &Path) -> Option<u32> {
    let text = |key: &str| entry.get(key).and_then(Value::as_str);
    let same = match wanted {
        Resumes::Nothing => false,
        Resumes::Latest => {
            text("kind") == Some("interactive") && text("cwd").map(Path::new) == Some(cwd)
        }
        Resumes::Session(id) => text("sessionId") == Some(id),
    };

    same.then(|| entry.get("pid")?.as_u64())
        .flatten()
        .and_then(|pid| u32::try_from(pid).ok())
}

/// Whether the process that wrote `entry` still runs: Linux also compares its start time, so a reused pid does not count.
fn live(entry: &Value, pid: u32) -> bool {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        let started = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().nth(19));

        return entry
            .get("procStart")
            .and_then(Value::as_str)
            .is_none_or(|wrote| started == Some(wrote));
    }

    !cfg!(target_os = "linux")
        && i32::try_from(pid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
            .is_some_and(|found| rustix::process::test_kill_process(found).is_ok())
}

fn registered(sessions: &Path, wanted: &Resumes<'_>, cwd: &Path) -> Option<u32> {
    let own = std::process::id();

    std::fs::read_dir(sessions)
        .ok()?
        .flatten()
        .find_map(|file| {
            let entry: Value = serde_json::from_slice(&std::fs::read(file.path()).ok()?).ok()?;
            let pid = holder_of(&entry, wanted, cwd)?;

            (pid != own && live(&entry, pid)).then_some(pid)
        })
}

fn open_lock(meta: &Path, ws: &str) -> std::io::Result<File> {
    let dir = meta.join("agent-locks");
    std::fs::create_dir_all(&dir)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(format!("{ws}.lock")))?;
    // it must outlive the exec: closing it drops the lock
    fcntl_setfd(&file, FdFlags::empty())?;

    Ok(file)
}

fn sessions_dir(var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    ob_launch::non_empty(var, "CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| ob_launch::non_empty(var, "HOME").map(|home| Path::new(&home).join(".claude")))
        .map(|base| base.join("sessions"))
}

/// Waits its turn, then execs; it returns only when that fails.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<i32, Failure> {
    let [ws, "--", command @ ..] = words else {
        return Err(Failure::say(USAGE));
    };
    let [program, args @ ..] = command else {
        return Err(Failure::say(USAGE));
    };
    let fault = |error: std::io::Error| Failure::say(format!("{ws}: {error}"));
    let lock = open_lock(&ctx.env.meta(), ws).map_err(fault)?;
    let (own, moved) = agent_words(command);
    let wanted = resumes(own);
    let sessions = sessions_dir(ctx.var);
    let cwd = match moved {
        Some(folder) => PathBuf::from(folder),
        None => std::env::current_dir().map_err(fault)?,
    };
    let mut said = false;

    loop {
        let locked = match fcntl_lock(&lock, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => true,
            Err(Errno::AGAIN | Errno::ACCESS) => false,
            Err(error) => return Err(fault(error.into())),
        };
        let other = sessions
            .as_deref()
            .and_then(|dir| registered(dir, &wanted, &cwd));

        if locked && other.is_none() {
            break;
        }
        if !said {
            let who = other.map_or_else(String::new, |pid| format!(" (pid {pid})"));
            drop(writeln!(
                ctx.err,
                "overbridge: {ws}'s agent is already running{who}. Waiting for it to exit"
            ));
            said = true;
        }
        std::thread::park_timeout(POLL);
    }

    Err(fault(std::process::Command::new(program).args(args).exec()))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::fresh(&["--name", "w"], None)]
    #[case::continued(&["--name", "w", "--continue"], Some(7))]
    #[case::continue_in_the_prompt(&["--", "--continue"], None)]
    #[case::same_session(&["--resume", "s1"], Some(7))]
    #[case::other_session(&["--resume", "s2"], None)]
    fn a_resume_finds_who_holds_the_conversation(#[case] args: &[&str], #[case] want: Option<u32>) {
        let entry = json!({ "pid": 7, "sessionId": "s1", "cwd": "/w", "kind": "interactive" });

        assert_eq!(holder_of(&entry, &resumes(args), Path::new("/w")), want);
    }

    #[test]
    fn a_dev_shells_own_flags_are_not_the_agents() {
        let words = [
            "sh",
            "-c",
            "enter",
            "overbridge-shell",
            "/w",
            "claude",
            "--resume",
            "s1",
        ];
        let (own, moved) = agent_words(&words);

        assert_eq!((resumes(own), moved), (Resumes::Session("s1"), Some("/w")));
    }

    #[test]
    fn continue_ignores_another_folder() {
        let entry = json!({ "pid": 7, "cwd": "/other", "kind": "interactive" });

        assert_eq!(holder_of(&entry, &Resumes::Latest, Path::new("/w")), None);
    }
}
