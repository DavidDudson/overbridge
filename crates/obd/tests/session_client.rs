//! `ob_life::run_hosted` against the real `obd` binary: the client starts a supervised agent in the session host, shows what it
//! printed and ends with the code the host reports once the supervisor lets the session go.

use std::cell::Cell;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use ob_life::{Hosted, SESSION_HOST_ENV, SocketApi, TermSize, Terminal, Vars, run_hosted};
use pretty_assertions::assert_eq;

/// The `obd serve` child, ended when the test is.
struct Serving {
    child: Child,
}

impl Drop for Serving {
    fn drop(&mut self) {
        let _killed = self.child.kill().is_ok();
        let _reaped = self.child.wait().is_ok();
    }
}

/// A short path: a unix socket path must fit `sockaddr_un`, and the default temp dir may not.
fn short_tmp() -> Result<tempfile::TempDir, Box<dyn Error>> {
    Ok(tempfile::Builder::new().prefix("obs").tempdir_in("/tmp")?)
}

fn serve(root: &Path) -> Result<(Serving, PathBuf), Box<dyn Error>> {
    let child = Command::new(env!("CARGO_BIN_EXE_obd"))
        .arg("serve")
        .env("OVERBRIDGE_ROOT", root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let sock = root.join(".overbridge/obd.sock");
    let now = Instant::now();
    let end = now.checked_add(Duration::from_secs(20)).unwrap_or(now);
    while !sock.exists() {
        assert!(Instant::now() < end, "obd never listened");
        std::thread::park_timeout(Duration::from_millis(20));
    }

    Ok((Serving { child }, sock))
}

#[derive(Default)]
struct Screen {
    out: Vec<u8>,
}

impl Terminal for Screen {
    fn size(&self) -> TermSize {
        TermSize { rows: 24, cols: 80 }
    }

    fn write(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
    }
}

#[test]
fn a_hosted_agent_is_shown_until_the_session_ends() -> Result<(), Box<dyn Error>> {
    let root = short_tmp()?;
    let (_serving, sock) = serve(root.path())?;
    let api = SocketApi::new(sock, Vec::new());
    let meta = root.path().join(".overbridge");
    let env: Vars = std::env::vars().collect();
    // the agent says hello, then ends itself with SIGTERM, which the supervisor takes as the end of the session
    let invoke = |args: &[String]| {
        Ok(ob_life::AgentInvocation {
            cmd: ["sh", "-c", "printf hello; kill -TERM $$", "sh"]
                .iter()
                .map(|item| (*item).to_owned())
                .chain(args.iter().cloned())
                .collect(),
            cwd: root.path().to_path_buf(),
            env: Vars::new(),
        })
    };
    let hosted = Hosted {
        ws: "w1",
        meta: &meta,
        extra: &[],
        invoke: &invoke,
        env: &env,
    };
    let var = |name: &str| (name == SESSION_HOST_ENV).then(|| "1".to_owned());
    let waits = Cell::new(0_u32);
    let wait = || {
        waits.set(waits.get() + 1);
        assert!(waits.get() < 400, "the session never ended");
        std::thread::park_timeout(Duration::from_millis(25));
    };
    let mut screen = Screen::default();

    let code = run_hosted(&var, &api, &hosted, &mut screen, &wait)?;

    assert_eq!(code, Some(1));
    assert!(
        String::from_utf8_lossy(&screen.out).contains("hello"),
        "output: {:?}",
        String::from_utf8_lossy(&screen.out)
    );

    Ok(())
}

#[test]
fn no_daemon_means_the_caller_supervises() -> Result<(), Box<dyn Error>> {
    let root = short_tmp()?;
    let api = SocketApi::new(root.path().join("none.sock"), Vec::new());
    let meta = root.path().join(".overbridge");
    let env = Vars::new();
    let invoke = |args: &[String]| {
        Ok(ob_life::AgentInvocation {
            cmd: args.to_vec(),
            cwd: root.path().to_path_buf(),
            env: Vars::new(),
        })
    };
    let hosted = Hosted {
        ws: "w1",
        meta: &meta,
        extra: &[],
        invoke: &invoke,
        env: &env,
    };
    let var = |name: &str| (name == SESSION_HOST_ENV).then(|| "1".to_owned());

    let code = run_hosted(&var, &api, &hosted, &mut Screen::default(), &|| {})?;

    assert_eq!(code, None);

    Ok(())
}
