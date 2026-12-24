//! `overbridge review coderabbit <dir>`: run the `CodeRabbit` CLI over the diff `review plan` scoped and write `<dir>/coderabbit-cli.json` for `review aggregate`
//! Whatever happens the file is written: a missing CLI, no login, a rate limit, a timeout or a crash each leave a result whose
//! status and reason the coverage table shows, never an empty clean one.
//!
//! A plan the folder lacks or a config that cannot be read is a failure before the CLI starts: `overbridge: <message>`, exit 1.

use std::io::Read;
use std::os::unix::fs::OpenOptionsExt as _;
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use ob_cli::Env;
use rustix::process::{Pid, Signal, kill_process_group};
use serde_json::{Value, json};

use super::coderabbit::{
    BIN, INSTALL_HINT, Mode, Run, auth_problem, outcome_of, review_args, unavailable,
};
use super::panel::CODERABBIT;
use super::print;
use crate::{Exit, Io};

/// The reviewer's result file, and the raw event stream kept beside it (not `.json`, so the aggregate does not read it).
const RESULT_FILE: &str = "coderabbit-cli.json";
const STREAM_FILE: &str = "coderabbit-cli.ndjson";

const USAGE: &str = "usage: overbridge review coderabbit <dir>";

/// How long `coderabbit auth status` may take.
const AUTH_LIMIT: Duration = Duration::from_secs(30);

/// The longest a review runs when the config names none: the local CLI is advisory, so a panel does not wait longer.
const DEFAULT_TIMEOUT_SECONDS: u32 = 300;

/// `review.coderabbit` in the config.
pub(super) struct Settings {
    /// `Some(true)`: the reviewer fails when it cannot run; `Some(false)`: it is left out; none: `auto`.
    pub(super) enabled: Option<bool>,
    pub(super) flags: Vec<String>,
    pub(super) timeout_seconds: u32,
}

/// The scope `review plan` saved in `plan.json`.
pub(super) struct Scope {
    pub(super) mode: Mode,
    pub(super) base: String,
}

/// What a finished child printed.
pub(super) struct Exec {
    pub(super) exit: i64,
    pub(super) timed_out: bool,
    pub(super) stdout: String,
    pub(super) stderr: String,
}

/// Runs a program in the repo; the error says why it could not start.
type Spawn<'run> = &'run dyn Fn(&[String], Duration) -> Result<Exec, String>;

/// What the run reads from the machine, so a test can name it.
pub(super) struct Host<'run> {
    pub(super) installed: &'run dyn Fn(&str) -> bool,
    /// Run a program in the repo, killed after the limit; the error is why it could not start.
    pub(super) exec: Spawn<'run>,
    /// `git merge-base <base> HEAD`: its output, or none when it failed.
    pub(super) merge_base: &'run dyn Fn(&str) -> Option<String>,
    pub(super) seconds: &'run dyn Fn() -> f64,
}

pub(super) fn settings_of(review: &Value) -> Settings {
    let found = review.get("coderabbit");
    let flags = found
        .and_then(|block| block.get("flags"))
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        });
    let timeout = found
        .and_then(|block| block.get("timeoutSeconds"))
        .and_then(Value::as_u64)
        .and_then(|seconds| u32::try_from(seconds).ok())
        .unwrap_or(DEFAULT_TIMEOUT_SECONDS);

    Settings {
        enabled: found
            .and_then(|block| block.get("enabled"))
            .and_then(Value::as_bool),
        flags,
        timeout_seconds: timeout,
    }
}

pub(super) fn scope_of(text: &str) -> Option<Scope> {
    let plan: Value = serde_json::from_str(text).ok()?;
    let scope = plan.get("scope")?;
    let base = scope.get("base")?.as_str()?.to_owned();
    let mode = if scope.get("mode").and_then(Value::as_str) == Some("working-tree") {
        Mode::WorkingTree
    } else {
        Mode::Branch
    };

    Some(Scope { mode, base })
}

/// The reviewer file's content and the raw stream, when the CLI ran.
pub(super) struct Reviewed {
    pub(super) result: Value,
    pub(super) stream: Option<String>,
}

fn failed(reason: &str) -> Reviewed {
    let result = json!({"persona": CODERABBIT, "inScope": true, "status": "failed", "reason": reason, "findings": []});

    Reviewed {
        result,
        stream: None,
    }
}

/// Run the review: the CLI's own problems are the result's status, never an error.
pub(super) fn review(settings: &Settings, scope: &Scope, root: &str, host: &Host<'_>) -> Reviewed {
    let required = settings.enabled == Some(true);

    if !(host.installed)(BIN) {
        let result = unavailable(
            &format!("the coderabbit CLI is not on PATH: {INSTALL_HINT}"),
            required,
        );

        return Reviewed {
            result,
            stream: None,
        };
    }
    let auth_args = [BIN, "auth", "status", "--agent"].map(str::to_owned);
    let auth = (host.exec)(&auth_args, AUTH_LIMIT).unwrap_or(Exec {
        exit: 0,
        timed_out: true,
        stdout: String::new(),
        stderr: String::new(),
    });

    if !auth.timed_out
        && let Some(problem) = auth_problem(auth.exit, &auth.stdout)
    {
        let result = unavailable(&format!("CodeRabbit is not usable: {problem}"), required);

        return Reviewed {
            result,
            stream: None,
        };
    }
    let Some(base_commit) = (host.merge_base)(&scope.base).filter(|found| !found.is_empty()) else {
        return failed(&format!(
            "git merge-base {} HEAD failed, so the review scope is unknown",
            scope.base
        ));
    };
    let started = (host.seconds)();
    let mut argv = vec![BIN.to_owned()];

    argv.extend(review_args(scope.mode, &base_commit, &settings.flags));
    let ran = match (host.exec)(
        &argv,
        Duration::from_secs(u64::from(settings.timeout_seconds)),
    ) {
        Ok(done) => done,
        Err(why) => return failed(&format!("could not start {BIN}: {why}")),
    };
    let result = outcome_of(&Run {
        exit: ran.exit,
        timed_out: ran.timed_out,
        seconds: (host.seconds)() - started,
        stdout: &ran.stdout,
        stderr: &ran.stderr,
        root,
        timeout_seconds: settings.timeout_seconds,
    });

    Reviewed {
        result,
        stream: Some(ran.stdout),
    }
}

/// The JSON line the agent reads: `{status, reason?, findings, file}`.
pub(super) fn summary(result: &Value, file: &Path) -> String {
    let mut out = serde_json::Map::new();

    out.insert(
        "status".to_owned(),
        result.get("status").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "findings".to_owned(),
        json!(
            result
                .get("findings")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        ),
    );
    out.insert("file".to_owned(), json!(file.display().to_string()));

    if let Some(reason) = result
        .get("reason")
        .filter(|found| found.as_str().is_some_and(|text| !text.is_empty()))
    {
        out.insert("reason".to_owned(), reason.clone());
    }

    Value::Object(out).to_string()
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;

    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?
        .write_all(text.as_bytes())
}

fn drain<Pipe: Read + Send + 'static>(pipe: Option<Pipe>) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();

        if let Some(mut open) = pipe {
            drop(open.read_to_end(&mut bytes));
        }

        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// Run `argv` in `dir` in its own process group, killed with all it started after `limit`.
pub(super) fn exec_in(dir: &Path, argv: &[String], limit: Duration) -> Result<Exec, String> {
    let (program, rest) = argv.split_first().ok_or_else(|| "no program".to_owned())?;
    let mut child = Command::new(program)
        .args(rest)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|fault| fault.to_string())?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(done)) => break Some(done),
            Ok(None) if start.elapsed() < limit => thread::park_timeout(Duration::from_millis(5)),
            _ => {
                timed_out = true;
                drop(child.kill());

                break child.wait().ok();
            }
        }
    };

    // a grandchild that outlives the CLI must not hold the pipes open; a group that is already gone is the goal
    if let Some(group) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) {
        kill_process_group(group, Signal::KILL).unwrap_or_default();
    }
    let exit = status.map_or(-1, |done| {
        done.code().map_or_else(
            || {
                done.signal()
                    .map_or(-1, |signal| 128_i64.saturating_add(i64::from(signal)))
            },
            i64::from,
        )
    });

    Ok(Exec {
        exit,
        timed_out,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

fn on_path(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt as _;

    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| {
            std::fs::metadata(dir.join(program))
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
    })
}

/// A failure: `overbridge: <message>` on stderr, exit 1.
fn fail(io: &mut Io<'_>, message: &str) -> Exit {
    drop(writeln!(io.err, "overbridge: {message}"));

    Exit::Code(1)
}

pub(super) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let [dir] = args else {
        return fail(io, USAGE);
    };

    if dir.starts_with('-') {
        return fail(io, USAGE);
    }
    let top =
        PathBuf::from(crate::git::run_out(&env.cwd, &["rev-parse", "--show-toplevel"]).stdout);

    if top.as_os_str().is_empty() {
        return fail(io, "not inside a git repository");
    }
    let repo = ob_cli::env::repo_of(&env.root, &top);
    let Some(config) = ob_config::load_root_layers(&env.root.join("config.yml"))
        .ok()
        .and_then(|layers| {
            ob_config::load_config_file(&top.join("overbridge.yml"), repo.as_deref(), &layers, None)
                .ok()
        })
    else {
        return fail(io, "could not read the overbridge config");
    };
    let Some(review_block) = config.get("review") else {
        return fail(io, "the overbridge config has no review block");
    };
    let settings = settings_of(review_block);
    let folder = Path::new(dir);
    let finish = |reviewed: &Reviewed, io: &mut Io<'_>| {
        let file = folder.join(RESULT_FILE);

        if let Err(fault) = write_private(&file, &format!("{}\n", reviewed.result)) {
            return fail(io, &format!("could not write {}: {fault}", file.display()));
        }

        if let Some(stream) = &reviewed.stream {
            let path = folder.join(STREAM_FILE);

            if let Err(fault) = write_private(&path, stream) {
                return fail(io, &format!("could not write {}: {fault}", path.display()));
            }
        }

        print(io, &summary(&reviewed.result, &file))
    };

    if settings.enabled == Some(false) {
        let result = json!({"persona": CODERABBIT, "inScope": false, "status": "skipped", "reason": "review.coderabbit.enabled is false", "findings": []});

        return finish(
            &Reviewed {
                result,
                stream: None,
            },
            io,
        );
    }
    let Some(scope) = std::fs::read_to_string(folder.join("plan.json"))
        .ok()
        .and_then(|text| scope_of(&text))
    else {
        return fail(
            io,
            &format!(
                "{dir}/plan.json not found or has no scope. Run overbridge review plan --out {dir} first"
            ),
        );
    };
    let clock = Instant::now();
    let exec = |argv: &[String], limit: Duration| exec_in(&top, argv, limit);
    let merge_base = |base: &str| {
        let out = crate::git::run_out(&top, &["merge-base", base, "HEAD"]);

        (out.ok && !out.stdout.is_empty()).then_some(out.stdout)
    };
    let seconds = || clock.elapsed().as_secs_f64();
    let host = Host {
        installed: &on_path,
        exec: &exec,
        merge_base: &merge_base,
        seconds: &seconds,
    };
    let reviewed = review(&settings, &scope, &top.display().to_string(), &host);

    finish(&reviewed, io)
}
