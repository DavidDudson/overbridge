//! `ob icebox` hands the command to a daemon that hosts the action API, and prints what the daemon's run printed.

use std::error::Error;
use std::io::Write as _;
use std::os::unix::net::UnixListener;
use std::path::Path;

use assert_cmd::Command;
use predicates::prelude::*;

/// A root under `/tmp`, short enough for the daemon's socket path.
fn short_root() -> Result<tempfile::TempDir, Box<dyn Error>> {
    Ok(tempfile::Builder::new().prefix("ob").tempdir_in("/tmp")?)
}

type Res = Result<(), Box<dyn Error>>;

/// Read one request off `stream`: the whole text once its body is in.
fn read_request(stream: &mut impl std::io::Read) -> Result<String, Box<dyn Error>> {
    let mut got = Vec::new();
    let mut buf = [0_u8; 4096];
    loop {
        let count = stream.read(&mut buf)?;
        got.extend_from_slice(buf.get(..count).unwrap_or_default());
        let text = String::from_utf8_lossy(&got).into_owned();
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let want = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .and_then(|digits| digits.parse::<usize>().ok())
            .unwrap_or(0);
        if body.len() >= want {
            return Ok(text);
        }
    }
}

fn ob(root: &Path) -> Result<Command, Box<dyn Error>> {
    let mut cmd = Command::cargo_bin("ob")?;
    cmd.env("OVERBRIDGE_ROOT", root)
        .env("XDG_RUNTIME_DIR", root)
        .env_remove("OVERBRIDGE_NAME")
        .env_remove("OVERBRIDGE_NO_SERVER")
        .env_remove(ob_action::LOCAL_VAR);

    Ok(cmd)
}

#[test]
fn a_daemon_that_hosts_actions_runs_the_command_and_its_output_is_printed() -> Res {
    let dir = short_root()?;
    let root = dir.path().canonicalize()?.join("root");
    let meta = root.join(".overbridge");
    std::fs::create_dir_all(&meta)?;
    std::fs::write(root.join("config.yml"), "version: 1\n")?;
    let listener = UnixListener::bind(meta.join("server.sock"))?;
    let daemon = std::thread::spawn(move || -> Result<String, String> {
        let (mut stream, _) = listener.accept().map_err(|error| error.to_string())?;
        let seen = read_request(&mut stream).map_err(|error| error.to_string())?;
        let body = r#"{"id":"act-1","status":"ok","output":"iceboxed w1\n","error":""}"#;
        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        stream
            .write_all(reply.as_bytes())
            .map_err(|error| error.to_string())?;

        Ok(seen)
    });

    ob(&root)?
        .args(["icebox", "w1", "--prune"])
        .assert()
        .success()
        .stdout("iceboxed w1\n");

    let seen = daemon.join().map_err(|_panic| "daemon thread panicked")??;
    assert!(seen.starts_with("POST /v1/action HTTP/1.1"), "{seen}");
    assert!(
        seen.contains(r#""action":"icebox""#) && seen.contains(r#""prune":true"#),
        "{seen}"
    );
    Ok(())
}

#[test]
fn a_process_the_daemon_started_runs_the_command_itself() -> Res {
    let dir = short_root()?;
    let root = dir.path().canonicalize()?.join("root");
    std::fs::create_dir_all(root.join(".overbridge"))?;
    std::fs::write(root.join("config.yml"), "version: 1\n")?;
    // no daemon listens, and the marker forbids asking one: the local command answers for an unknown workspace
    ob(&root)?
        .env(ob_action::LOCAL_VAR, "1")
        .args(["icebox", "nope"])
        .assert()
        .failure()
        .stdout(predicate::str::is_empty());
    Ok(())
}
