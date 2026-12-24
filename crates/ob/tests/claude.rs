//! `ob claude` against fake `claude` scripts on a real workspace root (a git repo, the state file and the agent record the hooks keep):
//! the supervisor's loop, relaunch, closing the pane, and the orchestrator's tab.

use std::error::Error;
use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

type Res<Out = ()> = Result<Out, Box<dyn Error>>;

/// A workspace root with workspace `w1` (repo `app`, a git repo) and a `claude` on the PATH that runs `body` with `$n` its run number.
struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    ctl: PathBuf,
}

fn world(body: &str) -> Res<World> {
    let dir = tempfile::tempdir()?;
    let base = dir.path().canonicalize()?;
    let (root, ctl, bin) = (base.join("root"), base.join("ctl"), base.join("bin"));

    for folder in [
        root.join("home"),
        root.join("claude-config"),
        root.join(".overbridge/agent"),
        root.join("w1/app"),
        ctl.clone(),
        bin.clone(),
    ] {
        std::fs::create_dir_all(folder)?;
    }
    let made = Command::new("git")
        .args(["init", "-q"])
        .arg(root.join("w1/app"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()?;

    assert!(made.status.success(), "git init failed");
    std::fs::write(
        root.join(".overbridge/state.json"),
        r#"{"version":1,"workspaces":{"w1":{"created":"2026-01-01T00:00:00.000Z","repos":{"app":{}}}}}"#,
    )?;
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n@@run@@\\n' \"$*\" >> {ctl}/runs\nprintf '%s\\n' \"$OVERBRIDGE_NAME\" >> {ctl}/names\nn=$(grep -c '^@@run@@$' {ctl}/runs)\n{body}\n",
        ctl = ctl.display(),
    );
    let claude = bin.join("claude");

    std::fs::write(&claude, script)?;
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))?;

    Ok(World {
        _dir: dir,
        root,
        ctl,
    })
}

impl World {
    fn path(&self) -> String {
        format!(
            "{}:{}",
            self.ctl
                .parent()
                .map_or(String::new(), |base| base.join("bin").display().to_string()),
            std::env::var("PATH").unwrap_or_default()
        )
    }

    fn vars(&self, extra: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
        let at = |name: &str| self.root.join(name).display().to_string();

        let mut all = vec![
            ("PATH", self.path()),
            ("HOME", at("home")),
            ("XDG_CACHE_HOME", at("cache")),
            ("CLAUDE_CONFIG_DIR", at("claude-config")),
            ("OVERBRIDGE_ROOT", self.root.display().to_string()),
            ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook".to_owned()),
            ("OVERBRIDGE_OB", "/opt/ob".to_owned()),
            ("OVERBRIDGE_PACKAGE", package().display().to_string()),
            ("OVERBRIDGE_SELF", env!("CARGO_BIN_EXE_ob").to_owned()),
            ("GIT_CONFIG_GLOBAL", "/dev/null".to_owned()),
            ("GIT_CONFIG_NOSYSTEM", "1".to_owned()),
        ];

        all.extend(extra.iter().map(|(key, value)| (*key, (*value).to_owned())));

        all
    }

    /// `ob claude <words>` in the background, with this world's environment alone.
    fn ob(&self, extra: &[(&'static str, &str)], words: &[&str]) -> Res<Child> {
        self.start("w1", extra, words)
    }

    fn start(&self, name: &str, extra: &[(&'static str, &str)], words: &[&str]) -> Res<Child> {
        Ok(Command::new(env!("CARGO_BIN_EXE_ob"))
            .arg("claude")
            .arg(name)
            .args(words)
            .env_clear()
            .envs(self.vars(extra))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?)
    }

    fn runs(&self) -> Vec<String> {
        std::fs::read_to_string(self.ctl.join("runs"))
            .unwrap_or_default()
            .split("@@run@@\n")
            .filter(|run| !run.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn launcher(&self) -> PathBuf {
        self.root.join(".overbridge/agent/w1.launcher.json")
    }

    /// The pid the supervisor recorded for itself, once it has started its agent.
    fn supervisor(&self) -> Res<u32> {
        let text = wait_for(|| std::fs::read_to_string(self.launcher()).ok())?;
        let launcher: serde_json::Value = serde_json::from_str(&text)?;

        Ok(u32::try_from(
            launcher
                .get("pid")
                .and_then(serde_json::Value::as_u64)
                .ok_or("pid")?,
        )?)
    }

    fn sleeper(&self) -> Res<u32> {
        let text = wait_for(|| std::fs::read_to_string(self.ctl.join("sleeper")).ok())?;

        Ok(text.trim().parse()?)
    }
}

fn package() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Poll until `look` has something: the processes under test are real, so there is no event to wait on but their files.
fn wait_for<Found>(look: impl Fn() -> Option<Found>) -> Res<Found> {
    let now = Instant::now();
    let end = now.checked_add(Duration::from_secs(30)).unwrap_or(now);

    while Instant::now() < end {
        if let Some(found) = look() {
            return Ok(found);
        }
        std::thread::park_timeout(Duration::from_millis(10));
    }

    Err("timed out".into())
}

fn alive(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit_once(')')
            .and_then(|(_, rest)| rest.trim_start().chars().next())
            .is_some_and(|state| state != 'Z')
    })
}

fn signal(name: &str, pid: u32) -> Res<()> {
    let sent = Command::new("kill")
        .arg(format!("-{name}"))
        .arg(pid.to_string())
        .status()?;

    assert!(sent.success(), "kill -{name} {pid}");

    Ok(())
}

fn finish(child: Child) -> Res<(i32, String)> {
    let Output { status, stderr, .. } = child.wait_with_output()?;

    Ok((status.code().unwrap_or(-1), String::from_utf8(stderr)?))
}

/// The agent record the hooks keep when the user closes a session: the supervisor lets the agent go.
const CLOSED: &str = "printf '{\"state\":\"end\",\"reason\":\"prompt_input_exit\"}' > $OVERBRIDGE_ROOT/.overbridge/agent/w1.json";

#[test]
fn a_plain_run_gives_the_agents_exit_code() -> Res<()> {
    let world = world("exit 7")?;
    let (code, _) = finish(world.ob(
        &[("OVERBRIDGE_NO_SUPERVISOR", "1")],
        &["--", "--model", "opus"],
    )?)?;

    assert_eq!(code, 7);
    assert_eq!(world.runs().len(), 1);
    assert!(
        !world.launcher().exists(),
        "a plain run has no supervisor to record"
    );

    Ok(())
}

#[test]
fn a_workspace_with_a_live_agent_does_not_start_another() -> Res<()> {
    let world = world("exit 0")?;
    let mut holder = Command::new(env!("CARGO_BIN_EXE_ob"))
        .args(["agent-exec", "w1", "--", "sh", "-c", "echo up; read _"])
        .env_clear()
        .envs(world.vars(&[]))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut up = String::new();
    BufReader::new(holder.stdout.as_mut().ok_or("stdout")?).read_line(&mut up)?;

    let mut child = world.ob(&[("OVERBRIDGE_NO_SUPERVISOR", "1")], &[])?;
    let mut said = String::new();
    BufReader::new(child.stderr.as_mut().ok_or("stderr")?).read_line(&mut said)?;

    assert!(said.contains("already running"), "{said}");
    assert_eq!(world.runs().len(), 0);
    drop(holder.stdin.take());
    holder.wait()?;
    assert_eq!(finish(child)?.0, 0);
    assert_eq!(world.runs().len(), 1);

    Ok(())
}

#[test]
fn the_supervisor_starts_the_agent_again_until_the_user_closes_the_session() -> Res<()> {
    let world = world(&format!(
        "if [ \"$n\" -eq 1 ]; then exit 0; fi\n{CLOSED}\nexit 4"
    ))?;
    let (code, said) = finish(world.ob(&[], &[])?)?;

    assert_eq!(code, 4, "{said}");
    assert_eq!(world.runs().len(), 2, "{said}");
    assert!(
        said.contains("the agent exited (0). Starting it again"),
        "{said}"
    );
    assert!(
        !world.launcher().exists(),
        "the supervisor clears its record"
    );

    Ok(())
}

#[test]
fn closing_the_pane_stops_the_whole_agent_tree() -> Res<()> {
    let world = world("sleep 300 &\necho $! > \"$(dirname \"$0\")/../ctl/sleeper\"\nwait")?;
    let child = world.ob(&[], &[])?;
    let (supervisor, sleeper) = (world.supervisor()?, world.sleeper()?);

    assert!(alive(sleeper));
    signal("TERM", supervisor)?;
    let (code, _) = finish(child)?;

    assert_eq!(code, 143);
    wait_for(|| (!alive(sleeper)).then_some(()))?;
    assert!(!world.launcher().exists(), "the launcher record is cleared");
    assert_eq!(world.runs().len(), 1, "a closed pane is not started again");

    Ok(())
}

#[test]
fn a_relaunch_request_starts_the_agent_again_at_once() -> Res<()> {
    let world = world(&format!(
        "if [ \"$n\" -eq 1 ]; then sleep 300; fi\n{CLOSED}\nexit 5"
    ))?;
    let child = world.ob(&[], &[])?;
    let supervisor = world.supervisor()?;

    wait_for(|| (world.runs().len() == 1).then_some(()))?;
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();

    std::fs::write(
        world.root.join(".overbridge/agent/w1.relaunch.json"),
        format!(r#"{{"session":"fresh","prompt":"carry on","requestedAtMs":{at}}}"#),
    )?;
    signal("USR2", supervisor)?;
    let (code, said) = finish(child)?;
    let runs = world.runs();

    assert_eq!((code, runs.len()), (5, 2), "{said}");
    assert!(
        runs.get(1)
            .is_some_and(|args| args.trim_end().ends_with("-- carry on")),
        "{runs:?}"
    );

    Ok(())
}

#[test]
fn the_orchestrator_triages_once_then_starts_fresh_sessions_until_it_is_closed() -> Res<()> {
    let world = world("if [ \"$n\" -eq 1 ]; then exit 0; fi\nsleep 300")?;
    let child = world.start("@root", &[], &[])?;
    let pid = child.id();

    wait_for(|| (world.runs().len() == 2).then_some(()))?;
    signal("TERM", pid)?;
    let (code, said) = finish(child)?;
    let runs = world.runs();

    assert_eq!(code, 143, "{said}");
    assert!(
        runs.first()
            .is_some_and(|args| args.trim_end().ends_with("Then stop."))
    );
    assert!(
        runs.get(1)
            .is_some_and(|args| !args.trim_end().ends_with("Then stop."))
    );
    assert!(
        said.contains("@root: claude exited. Starting a fresh session"),
        "{said}"
    );

    Ok(())
}

#[test]
fn a_hang_up_of_the_orchestrators_claude_ends_its_loop() -> Res<()> {
    let world = world("kill -HUP $$")?;
    let (code, said) = finish(world.start("@root", &[], &[])?)?;

    assert_eq!((code, world.runs().len()), (1, 1), "{said}");

    Ok(())
}
