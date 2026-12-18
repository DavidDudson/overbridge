//! The real `ptyd` binary: kill the GUI and the session keeps running, the next GUI sees the screen; idle cost stays small.

use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const SOCKET_WAIT: Duration = Duration::from_secs(20);

type Client = BufReader<UnixStream>;

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        drop(self.0.kill());
        drop(self.0.wait());
    }
}

fn start(sock: &Path, root: &Path) -> io::Result<Daemon> {
    let child = Command::new(env!("CARGO_BIN_EXE_ptyd"))
        .arg("--root")
        .arg(root)
        .arg("--socket")
        .arg(sock)
        .args(["--idle-exit-secs", "0"])
        .stdin(Stdio::null())
        .spawn()?;

    Ok(Daemon(child))
}

/// Connect, retrying while the daemon binds: a deadline, not a sleep.
fn connect(sock: &Path) -> io::Result<UnixStream> {
    let end = Instant::now()
        .checked_add(SOCKET_WAIT)
        .ok_or_else(|| io::Error::other("deadline overflow"))?;
    loop {
        match UnixStream::connect(sock) {
            Ok(stream) => return Ok(stream),
            Err(err) if Instant::now() >= end => return Err(err),
            Err(_) => std::thread::yield_now(),
        }
    }
}

fn request(sock: &Path, body: &Value) -> io::Result<Client> {
    let mut stream = connect(sock)?;
    stream.set_read_timeout(Some(SOCKET_WAIT))?;
    stream.write_all(format!("{body}\n").as_bytes())?;

    Ok(BufReader::new(stream))
}

fn line(reader: &mut Client) -> io::Result<Value> {
    let mut text = String::new();
    reader.read_line(&mut text)?;

    Ok(serde_json::from_str(&text)?)
}

/// Output frames until `want` has appeared in them.
fn read_until(reader: &mut Client, want: &str) -> io::Result<String> {
    let mut seen = String::new();
    while !seen.contains(want) {
        let mut head = [0_u8; 5];
        reader.read_exact(&mut head)?;
        let [_tag, first, second, third, fourth] = head;
        let len = usize::try_from(u32::from_be_bytes([first, second, third, fourth]))
            .map_err(io::Error::other)?;
        let mut payload = vec![0_u8; len];
        reader.read_exact(&mut payload)?;
        seen.push_str(&String::from_utf8_lossy(&payload));
    }

    Ok(seen)
}

fn spawn_session(sock: &Path, id: &str, script: &str) -> io::Result<()> {
    let spawned = line(&mut request(
        sock,
        &json!({ "op": "spawn", "id": id, "argv": ["sh", "-c", script], "cwd": "/" }),
    )?)?;
    assert_eq!(spawned.get("ok"), Some(&json!(true)), "spawned: {spawned}");

    Ok(())
}

#[test]
fn killing_the_gui_keeps_the_session_and_the_next_gui_sees_the_screen() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let sock = dir.path().join("p.sock");
    let _daemon = start(&sock, dir.path())?;
    spawn_session(&sock, "agent", "echo first-screen; cat")?;

    let mut gui = request(&sock, &json!({ "op": "attach", "id": "agent" }))?;
    assert_eq!(line(&mut gui)?, json!({ "ok": true }), "attach");
    read_until(&mut gui, "first-screen")?;
    drop(gui);

    let mut again = request(&sock, &json!({ "op": "attach", "id": "agent" }))?;
    assert_eq!(line(&mut again)?, json!({ "ok": true }), "reattach");
    read_until(&mut again, "first-screen")?;
    let typed = line(&mut request(
        &sock,
        &json!({ "op": "input", "id": "agent", "text": "typed-after\n" }),
    )?)?;
    assert_eq!(typed, json!({ "ok": true }), "input");
    read_until(&mut again, "typed-after")?;

    Ok(())
}

#[test]
fn a_second_ptyd_on_the_same_socket_does_nothing_and_exits() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let sock = dir.path().join("p.sock");
    let _first = start(&sock, dir.path())?;
    connect(&sock)?;

    let mut second = start(&sock, dir.path())?;
    let status = second.0.wait()?;
    assert!(
        status.success(),
        "a live holder makes the start a no-op: {status}"
    );

    Ok(())
}

/// utime + stime of `pid` in clock ticks (100 a second).
fn cpu_ticks(pid: u32) -> io::Result<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
    let rest = stat.rsplit_once(')').map_or("", |(_, tail)| tail);

    Ok(rest
        .split_whitespace()
        .skip(11)
        .take(2)
        .filter_map(|field| field.parse::<u64>().ok())
        .sum())
}

/// Idle budget: 20 quiet sessions cost the daemon at most 10 ticks (1 % of a CPU) over 10 s. It waits those 10 s on the wall
/// clock on purpose, so it runs on demand: `cargo test -p ob-pty --test ptyd -- --ignored`.
#[test]
#[ignore = "waits 10 s of wall clock to measure idle CPU"]
fn twenty_quiet_sessions_stay_under_one_percent_of_a_cpu() -> io::Result<()> {
    const BUDGET_TICKS: u64 = 10;
    let dir = tempfile::tempdir()?;
    let sock = dir.path().join("p.sock");
    let daemon = start(&sock, dir.path())?;
    for step in 0..20 {
        spawn_session(&sock, &format!("s{step}"), "cat")?;
    }
    let pid = daemon.0.id();
    std::thread::park_timeout(Duration::from_secs(1));
    let before = cpu_ticks(pid)?;
    std::thread::park_timeout(Duration::from_secs(10));
    let spent = cpu_ticks(pid)?.saturating_sub(before);

    assert!(
        spent <= BUDGET_TICKS,
        "idle daemon used {spent} ticks in 10 s (budget {BUDGET_TICKS})"
    );

    Ok(())
}
