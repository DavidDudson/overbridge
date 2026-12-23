//! `ob`: runs every command in Rust, an external `overbridge-<name>` from `PATH` when no command owns the name.

use std::io::{BufRead as _, IsTerminal as _, Write as _};
use std::os::unix::process::CommandExt as _;
use std::process::Command;

use anyhow::{Context as _, Result};
use ob::{
    CLIENTS, DAEMON, EXPLORE, GUARD, LIFE, MODS, PERF, PORTED, PROPOSE, PROPOSE_UI, PRS, REQUEST,
    Route, SERVER, SIDEBAR, WORK, WORKLIST, is_mcp, route,
};
use ob_cli::{Env, GitCli, Outcome};
use ob_job::calls::CallRoute;

mod sandbox_cmd;
mod top_cmd;

/// What a handler gives: its exit code, or none when the command is not its own.
type Handled = Option<i32>;

/// Run the command in Rust when a handler owns it: its exit code.
fn rust_command(args: &[std::ffi::OsString]) -> Handled {
    let handlers: [fn(&[std::ffi::OsString]) -> Handled; 21] = [
        shell_command,
        check,
        work,
        life,
        request,
        explore,
        perf,
        sidebar,
        worklist,
        prs_pane,
        top_cmd::run,
        guard,
        propose,
        propose_ui,
        mods,
        daemon_command,
        server_command,
        history,
        // stats export is always native too: the TypeScript command is gone
        stats,
        // skills lint is always native: the TypeScript command is gone
        skills,
        sandbox_cmd::run,
    ];

    handlers.iter().find_map(|handler| handler(args))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();

    // `ob mcp` is the tool server: there is no TypeScript one to fall back to.
    if is_mcp(&args) {
        return ob_mcp::run_child().map_err(anyhow::Error::from);
    }

    if matches!(args.as_slice(), [flag] if flag == "--version" || flag == "-V") {
        writeln!(
            std::io::stdout(),
            "overbridge {}",
            env!("CARGO_PKG_VERSION")
        )?;
        return Ok(());
    }

    // git runs this on every hook of an agent's commit: before any other lookup
    if let Some((_, rest)) = args.split_first().filter(|(first, _)| *first == "git-hook") {
        let words: Vec<String> = rest
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();

        let root = Env::from_process().map_or_default(|env| env.root);

        std::process::exit(ob_ws::git_hook_main(&words, root, self_command()));
    }

    let started = std::time::Instant::now();

    if let Some(code) = rust_command(&args) {
        note_call(&args, started, Some(CallRoute::Rust), Some(code));
        std::process::exit(code);
    }

    match native(&args) {
        Some(Native::Printed { text, notes }) => {
            // a closed stderr cannot be reported anywhere
            write!(std::io::stderr(), "{notes}").unwrap_or_default();

            let written = std::io::stdout()
                .write_all(text.as_bytes())
                .context("cannot write to stdout");
            note_call(
                &args,
                started,
                Some(CallRoute::Rust),
                Some(i32::from(written.is_err())),
            );

            return written;
        }
        Some(Native::Failed(message)) => {
            // a closed stderr cannot be reported anywhere
            writeln!(std::io::stderr(), "overbridge: {message}").unwrap_or_default();
            note_call(&args, started, Some(CallRoute::Rust), Some(1));
            std::process::exit(1);
        }
        None => {}
    }

    let code = external_or_unknown(&args, started)?;

    std::process::exit(code);
}

/// Run `overbridge-<name>` from `PATH` (git-style) for a name no command owns, or refuse it with the help.
///
/// The exit code of the refusal; an external replaces the process, so its own exit is not seen here. It is told the root, how to call overbridge back
/// and the workspace this process is bound to.
fn external_or_unknown(args: &[std::ffi::OsString], started: std::time::Instant) -> Result<i32> {
    let path = std::env::var("PATH").unwrap_or_default();
    let name = args
        .first()
        .map_or_default(|first| first.to_string_lossy().into_owned());

    let Some(program) = args
        .first()
        .and_then(|first| first.to_str())
        .and_then(|first| ob_cli::help::external_command(first, &path))
    else {
        // a closed stderr cannot be reported anywhere
        writeln!(
            std::io::stderr(),
            "overbridge: {}",
            ob_cli::help::unknown(&name, &path)
        )
        .unwrap_or_default();
        note_call(args, started, Some(CallRoute::Rust), Some(1));

        return Ok(1);
    };

    note_call(args, started, Some(CallRoute::Rust), None);
    let mut command = Command::new(&program);
    command
        .args(args.iter().skip(1))
        .env("OVERBRIDGE_SELF", self_command().join(" "));

    if let Some(env) = Env::from_process() {
        command.env("OVERBRIDGE_ROOT", &env.root);

        if let Some(ws) = &env.name {
            command.env("OVERBRIDGE_NAME", ws);
        }
    }

    // exec replaces this process, so the shim adds one execve and nothing stays resident
    let err = command.exec();

    Err(err).with_context(|| format!("cannot run {}", program.display()))
}

/// Append the row of one call to `<meta>/calls/calls.jsonl`.
fn note_call(
    args: &[std::ffi::OsString],
    started: std::time::Instant,
    route: Option<CallRoute>,
    exit: Option<i32>,
) {
    let Some(words) = args
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<Vec<String>>>()
    else {
        return;
    };
    let Some(env) = Env::from_process() else {
        return;
    };

    ob_job::calls::note(
        &env.meta(),
        |key| std::env::var(key).ok(),
        ob_job::calls::Finished {
            words: &words,
            ws: env.name,
            at: epoch_ms(),
            ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            interactive: std::io::stdin().is_terminal(),
            route,
            exit,
        },
    );
}

/// Epoch milliseconds now.
fn epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// `shell`: the exit code of its command; a failure is reported here, never handed to TypeScript.
fn shell_command(args: &[std::ffi::OsString]) -> Handled {
    if args.first()? != "shell" {
        return None;
    }
    let refuse = |why: &str| {
        // a closed stderr cannot be reported anywhere
        writeln!(std::io::stderr(), "overbridge: {why}").unwrap_or_default();

        Some(1)
    };
    let Some(env) = Env::from_process() else {
        return refuse("cannot resolve the workspaces root or this workspace's name");
    };
    let Some(words) = args
        .iter()
        .skip(1)
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<Vec<String>>>()
    else {
        return refuse("an argument is not valid UTF-8");
    };
    let mut stderr = std::io::stderr();
    let mut log = |line: &str| {
        // a closed stderr cannot be reported anywhere
        writeln!(stderr, "{line}").unwrap_or_default();
    };

    Some(ob_check::run_shell(&env, &words, &mut log))
}

/// Run `ob check` and the other clients in Rust: the exit code, or None to run the TypeScript CLI; `check` reports what it cannot read itself.
fn check(args: &[std::ffi::OsString]) -> Option<i32> {
    let Some(env) = Env::from_process() else {
        return args.first().is_some_and(|arg| arg == "check").then(|| {
            // a closed stderr cannot be reported anywhere
            writeln!(
                std::io::stderr(),
                "overbridge: cannot find the overbridge root"
            )
            .unwrap_or_default();

            1
        });
    };

    if route(CLIENTS, args) != Route::Rust {
        return None;
    }
    let mut stderr = std::io::stderr();
    let mut log = |line: &str| {
        // a closed stderr cannot be reported anywhere
        writeln!(stderr, "{line}").unwrap_or_default();
    };

    if let [explore, shell, repo] = args
        && explore == "explore"
        && shell == "shell"
        && let Some(repo) = repo.to_str()
    {
        let ob_check::Exit::Code(code) = ob_check::run_explore_shell(&env, repo, &mut log);

        return Some(code);
    }

    if args.first().is_some_and(|arg| arg != "check") {
        let all: Vec<String> = args
            .iter()
            .map(|arg| arg.to_str().map(str::to_owned))
            .collect::<Option<_>>()?;

        let mut serve = || match ob_cli::refresh::run(&env, &GitCli, &all, &mut log) {
            ob_cli::refresh::Exit::Code(code) => Some(code),
            ob_cli::refresh::Exit::Fallback => None,
        };
        let Some(job) = ob_cli::refresh::job_of(&all) else {
            return serve();
        };

        // the TypeScript CLI records its own row when this falls back, so only a run served here is recorded
        return ob_job::timed(
            &env.meta(),
            job,
            epoch_ms,
            |err| {
                // a closed stderr cannot be reported anywhere
                writeln!(
                    std::io::stderr(),
                    "overbridge: could not record the job: {err}"
                )
                .unwrap_or_default();
            },
            serve,
        );
    }

    let Some(words) = args
        .iter()
        .skip(1)
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<Vec<String>>>()
    else {
        log("overbridge: check takes arguments that are valid UTF-8");

        return Some(1);
    };
    let vars = |name: &str| std::env::var(name).ok();
    let mut stdout = std::io::stdout();
    let ob_check::Exit::Code(code) = ob_check::run(&env, &words, &vars, &mut log, &mut stdout);
    stdout.flush().unwrap_or_default();

    Some(code)
}

/// Run a workspace lifecycle command in Rust: the exit code, or None to run the TypeScript CLI (nothing was printed or changed).
fn life(args: &[std::ffi::OsString]) -> Option<i32> {
    let env = Env::from_process()?;

    if route(LIFE, args) != Route::Rust {
        return None;
    }
    let words: Vec<String> = args
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    if let Some(code) = forward(&words) {
        return Some(code);
    }
    let (mut stdout, mut stderr) = (std::io::stdout(), std::io::stderr());
    let code = life_local(&env, &words, &mut stdout, &mut stderr);
    std::io::stdout().flush().unwrap_or_default();

    code
}

/// Run a workspace lifecycle command in this process, writing to `out` and `err`.
fn life_local(
    env: &Env,
    words: &[String],
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> Option<i32> {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())?;

    let mux = ob_life::tmux(
        &|key| std::env::var(key).ok(),
        Some(&env.meta().join("tmux.conf")),
    );
    let obd = obd_api();
    let host = obd
        .as_ref()
        .filter(|_| ob_life::enabled(&|key| std::env::var(key).ok()));

    ob_life::run(
        env,
        words,
        &mut ob_life::Io {
            now_ms,
            out,
            err,
            mux: &mux,
            var: &|key| std::env::var(key).ok(),
            host,
            obd: obd.as_ref(),
            stdin: &|| {
                let mut text = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).unwrap_or_default();

                text
            },
        },
    )
}

/// Send a lifecycle command to the daemon's action API when it hosts one: its exit code, or none to run it here.
///
/// A daemon that is down or does not host actions leaves the command to this process, and so does the process the daemon
/// started to run an action, which would otherwise ask itself.
fn forward(words: &[String]) -> Option<i32> {
    let var = |key: &str| std::env::var(key).ok();
    if !obd_client::forwarding_allowed(var) {
        return None;
    }
    let (action, args) = ob_action::from_words(words)?;
    let client = obd_client::Client::from_env(
        var,
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        Vec::new(),
        std::time::SystemTime::now(),
    );
    let pid = std::process::id();
    let key = format!("cli-{pid}-{}", epoch_ms());
    match obd_client::send_action(&client, (&format!("cli-{pid}"), &key), action, args) {
        obd_client::Sent::Done(done) => {
            // a closed stdout or stderr cannot be reported anywhere
            write!(std::io::stdout(), "{}", done.output).unwrap_or_default();
            write!(std::io::stderr(), "{}", done.error).unwrap_or_default();
            std::io::stdout().flush().unwrap_or_default();

            if done.status == ob_action::Status::Running {
                writeln!(
                    std::io::stderr(),
                    "overbridge: action {} is still running",
                    done.id
                )
                .unwrap_or_default();
            }

            Some(i32::from(done.status != ob_action::Status::Ok))
        }
        obd_client::Sent::Refused(refusal) => {
            writeln!(std::io::stderr(), "overbridge: {}", refusal.error).unwrap_or_default();

            Some(1)
        }
        obd_client::Sent::Indeterminate(why) => {
            writeln!(
                std::io::stderr(),
                "overbridge: {why}; the command may have run, check before repeating it"
            )
            .unwrap_or_default();

            Some(1)
        }
        obd_client::Sent::Unreachable => None,
    }
}

/// obd's session host, unless the server is disabled (`OVERBRIDGE_NO_SERVER`): where `claude` runs the agent when asked, and `rm` ends sessions.
fn obd_api() -> Option<ob_life::SocketApi> {
    if std::env::var("OVERBRIDGE_NO_SERVER").is_ok_and(|value| !value.is_empty()) {
        return None;
    }
    let client = obd_client::Client::from_env(
        |key| std::env::var(key).ok(),
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        Vec::new(),
        std::time::SystemTime::now(),
    );
    let headers = client
        .headers()
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect();

    let api = ob_life::SocketApi::new(client.sock(), headers);

    Some(api.reviving(std::sync::Arc::new(move || {
        let _up = client.owns_sweep(std::time::Duration::from_secs(2));
    })))
}

/// Asks the daemon to decide the request a person was shown, as the holder of its human token; Unreachable when it cannot, and the pane decides itself.
///
/// The key names the decision, so two frontends confirming the same request at the same digest run it once.
fn forward_request(
    client: &obd_client::Client,
    id: &str,
    digest: &str,
    verdict: ob_request_cmd::Verdict,
) -> ob_request_cmd::Forwarded {
    use ob_request_cmd::{Forwarded, Verdict};

    let Some(token) = obd_client::human_token(client) else {
        return Forwarded::Unreachable;
    };
    let (action, word) = match verdict {
        Verdict::Once => (ob_action::Action::RequestApprove, "once"),
        Verdict::Workspace => (ob_action::Action::RequestApprove, "workspace"),
        Verdict::Deny => (ob_action::Action::RequestDeny, "deny"),
    };
    let mut args = serde_json::Map::new();

    args.insert("id".to_owned(), id.into());
    args.insert("digest".to_owned(), digest.into());

    if verdict == Verdict::Workspace {
        args.insert("workspace".to_owned(), true.into());
    }

    let key = format!("{id}:{digest}:{word}");

    match obd_client::send_human_action(
        client,
        (&format!("tui-{}", std::process::id()), &key),
        action,
        args,
        &token,
    ) {
        obd_client::Sent::Unreachable => Forwarded::Unreachable,
        obd_client::Sent::Done(done) => Forwarded::Answered(match done.status {
            ob_action::Status::Failed => Err(if done.error.is_empty() {
                done.output
            } else {
                done.error
            }),
            ob_action::Status::Ok | ob_action::Status::Running => Ok(()),
        }),
        obd_client::Sent::Refused(refusal) => Forwarded::Answered(Err(refusal.error)),
        obd_client::Sent::Indeterminate(reason) => Forwarded::Answered(Err(reason)),
    }
}

/// Run `request` in Rust: its exit code, or None when the command is not `request`.
fn request(args: &[std::ffi::OsString]) -> Option<i32> {
    if route(REQUEST, args) != Route::Rust {
        return None;
    }
    let (mut stdout, mut stderr) = (std::io::stdout(), std::io::stderr());
    let Some(env) = Env::from_process() else {
        // a closed stderr cannot be reported anywhere
        writeln!(stderr, "overbridge: HOME is not set").unwrap_or_default();

        return Some(1);
    };
    let words: Vec<String> = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let mut io = ob_request_cmd::Io {
        out: &mut stdout,
        err: &mut stderr,
    };
    let code = if words.first().is_some_and(|word| word == "requests") {
        let client = obd_client::Client::from_env(
            |key| std::env::var(key).ok(),
            rustix::process::getuid().as_raw(),
            &std::env::temp_dir(),
            Vec::new(),
            std::time::SystemTime::now(),
        );
        let forward =
            |id: &str, digest: &str, verdict| forward_request(&client, id, digest, verdict);

        ob_request_cmd::requests_pane(&env, &forward, &mut io)
    } else {
        ob_request_cmd::run(&env, &words, &mut io)
    };
    std::io::stdout().flush().unwrap_or_default();

    Some(code)
}

/// Run the bare `worklist` pane in Rust: the exit code, or None for another `worklist` command.
fn worklist(args: &[std::ffi::OsString]) -> Option<i32> {
    if route(WORKLIST, args) != Route::Rust || args.len() != 1 {
        return None;
    }
    let mut stderr = std::io::stderr();
    // the TypeScript CLI hands `worklist` back to ob, so no root is an error here, never a fallback
    let Some(env) = Env::from_process() else {
        writeln!(stderr, "overbridge: cannot find the workspaces root").unwrap_or_default();

        return Some(1);
    };
    let var = |key: &str| std::env::var(key).ok();
    let mux = ob_life::tmux(&var, None);

    Some(ob_worklist_run::run(env, self_command(), &mux, &mut stderr))
}

/// Run the bare `prs` or `reviews` pane in Rust: the exit code, or None for another command of theirs.
fn prs_pane(args: &[std::ffi::OsString]) -> Option<i32> {
    if route(PRS, args) != Route::Rust || args.len() != 1 {
        return None;
    }

    let reviews = args.first().is_some_and(|word| word == "reviews");
    let mut stderr = std::io::stderr();
    // the TypeScript CLI hands the pane back to ob, so no root is an error here, never a fallback
    let Some(env) = Env::from_process() else {
        writeln!(stderr, "overbridge: cannot find the workspaces root").unwrap_or_default();

        return Some(1);
    };
    let var = |key: &str| std::env::var(key).ok();
    let mux = ob_life::tmux(&var, None);

    Some(ob_prs_run::run(
        env,
        self_command(),
        &mux,
        reviews,
        &mut stderr,
    ))
}

/// Run `explore` in Rust: the exit code, or None to run the TypeScript CLI (nothing was printed or changed).
fn explore(args: &[std::ffi::OsString]) -> Option<i32> {
    let env = Env::from_process()?;

    if route(EXPLORE, args) != Route::Rust {
        return None;
    }
    let words: Vec<String> = args
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    let var = |key: &str| std::env::var(key).ok();
    let mux = ob_life::tmux(&var, None);
    let own = self_command();
    let mut stderr = std::io::stderr();

    ob_explore::run(
        &env,
        &words,
        &mut ob_explore::Io {
            mux: &mux,
            self_command: &own,
            err: &mut stderr,
        },
    )
}

/// The pane's daemon and tab, for `overbridge perf`.
struct PerfHost {
    client: obd_client::Client,
    meta: std::path::PathBuf,
    mux: Box<dyn ob_mux::Mux>,
}

impl ob_perf_cmd::Host for PerfHost {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0))
    }

    fn refresh(&mut self, force: bool) -> Result<(), String> {
        // a tick only queues the rebuild, so a key is never held up behind it; the user's `r` waits for it
        let (path, wait) = if force {
            ("/refresh/perf?force=1", 20)
        } else {
            ("/refresh/perf?async=1", 2)
        };
        let opts = obd_client::CallOptions {
            timeout: Some(std::time::Duration::from_secs(wait)),
            body: None,
        };

        match self.client.call("POST", path, &opts) {
            Some(reply) => ob_perf_cmd::refresh_outcome(reply.status, &reply.body),
            None => Err("server unavailable: showing the last views".to_owned()),
        }
    }

    fn focused(&self) -> bool {
        let view = ob_mux::view::read(&self.meta, self.mux.as_ref(), self.now_ms());

        ob_mux::view::is_focused("@perf", &view)
    }
}

/// Run `perf` in Rust: the exit code, or None when the environment or arguments are not the pane's.
fn perf(args: &[std::ffi::OsString]) -> Handled {
    if args.len() != 1 || route(PERF, args) != Route::Rust {
        return None;
    }
    let env = Env::from_process()?;
    let var = |key: &str| std::env::var(key).ok();
    let meta = env.root.join(".overbridge");
    let mut host = PerfHost {
        client: obd_client::Client::from_env(
            var,
            rustix::process::getuid().as_raw(),
            &std::env::temp_dir(),
            Vec::new(),
            std::time::SystemTime::now(),
        ),
        meta: meta.clone(),
        mux: Box::new(ob_life::tmux(&var, None)),
    };

    Some(match ob_perf_cmd::run(&meta, &mut host) {
        Ok(()) => 0,
        Err(err) => {
            writeln!(std::io::stderr(), "overbridge: perf: {err}").unwrap_or_default();

            1
        }
    })
}

/// Run `sidebar` in Rust: the exit code, or None to run the TypeScript CLI.
fn sidebar(args: &[std::ffi::OsString]) -> Option<i32> {
    let env = Env::from_process()?;

    if route(SIDEBAR, args) != Route::Rust {
        return None;
    }
    let words: Vec<String> = args
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    let var = |key: &str| std::env::var(key).ok();
    let mux = ob_life::tmux(&var, None);
    let own = self_command();
    let mut stderr = std::io::stderr();
    let remove = |ws: &str| begin_removal(&env, &mux, &own, ws, Some("kill"));

    ob_sidebar_run::run(
        &env,
        &words,
        &mut ob_sidebar_run::RunIo {
            mux: &mux,
            self_command: &own,
            version: env!("CARGO_PKG_VERSION"),
            events: server_socket(),
            ping: presence_ping(&own),
            next: next_tab(),
            remove: &remove,
            err: &mut stderr,
        },
    )
}

/// Begin removing `ws` in the background and leave its tab; the words it was refused with. The `kill` cause discards unsaved work.
fn begin_removal(
    env: &Env,
    mux: &dyn ob_life::Session,
    own: &[String],
    ws: &str,
    cause: Option<&str>,
) -> Option<String> {
    let spawn = ob_life::worker_spawner(env, own.to_vec());
    let io = ob_life::BeginIo {
        now_ms: epoch_ms(),
        mux,
        spawn: &spawn,
    };
    let begin = ob_life::Begin {
        previous: None,
        landing: ob_life::Landing::Always,
        cause,
    };

    ob_life::begin_removal(env, ws, &begin, &io)
        .err()
        .map(|fault| fault.to_string())
}

/// The server's socket, for a pane that follows its change stream; none when the server is switched off.
fn server_socket() -> Option<std::path::PathBuf> {
    let client = obd_client::Client::from_env(
        |key| std::env::var(key).ok(),
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        Vec::new(),
        std::time::SystemTime::now(),
    );

    (!client.disabled).then(|| client.sock())
}

/// The sidebar's presence ping: a `GET /sweep` to the server, which is started (`<own> serve`) when none answers.
fn presence_ping(own: &[String]) -> std::sync::Arc<ob_sidebar_run::Ping> {
    let serve: Vec<String> = own
        .iter()
        .cloned()
        .chain(std::iter::once("serve".to_owned()))
        .collect();
    let client = obd_client::Client::from_env(
        |key| std::env::var(key).ok(),
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        serve,
        std::time::SystemTime::now(),
    );

    std::sync::Arc::new(move |timeout| {
        let _answered = client.owns_sweep(timeout);
    })
}

/// The sidebar's next-tab key: the server's `next` action, run here only when no server takes it. Prints nothing, since the pane owns the terminal.
fn next_tab() -> std::sync::Arc<dyn Fn() + Send + Sync> {
    std::sync::Arc::new(|| {
        let var = |key: &str| std::env::var(key).ok();
        let sent = if obd_client::forwarding_allowed(var) {
            let client = obd_client::Client::from_env(
                var,
                rustix::process::getuid().as_raw(),
                &std::env::temp_dir(),
                Vec::new(),
                std::time::SystemTime::now(),
            );
            let pid = std::process::id();

            obd_client::send_action(
                &client,
                (
                    &format!("sidebar-{pid}"),
                    &format!("sidebar-{pid}-{}", epoch_ms()),
                ),
                ob_action::Action::Next,
                serde_json::Map::new(),
            )
        } else {
            obd_client::Sent::Unreachable
        };

        // a refusal means the daemon ran nothing (an older build does not know the action), so running it here cannot run it twice
        if matches!(
            sent,
            obd_client::Sent::Unreachable | obd_client::Sent::Refused(_)
        ) && let Some(env) = Env::from_process()
        {
            let _ran = life_local(
                &env,
                &["next".to_owned()],
                &mut std::io::sink(),
                &mut std::io::sink(),
            );
        }
    })
}

/// The command that runs this program again: `OVERBRIDGE_SELF`, else the executable itself.
fn self_command() -> Vec<String> {
    std::env::var("OVERBRIDGE_SELF")
        .ok()
        .filter(|own| !own.is_empty())
        .map_or_else(
            || {
                vec![std::env::current_exe().map_or_else(
                    |_unknown| "ob".to_owned(),
                    |path| path.to_string_lossy().into_owned(),
                )]
            },
            |own| own.split(' ').map(str::to_owned).collect(),
        )
}

/// Print `question` and read the user's answer from stdin: only a `y` is a yes.
fn ask(question: &str) -> bool {
    // a closed stdout cannot be reported anywhere, and no answer is a no
    write!(std::io::stdout(), "{question}").unwrap_or_default();
    std::io::stdout().flush().unwrap_or_default();
    let mut line = String::new();

    std::io::stdin().lock().read_line(&mut line).is_ok() && line.trim().eq_ignore_ascii_case("y")
}

/// Run `guard` in Rust: the exit code, or None to run the TypeScript CLI (nothing was printed).
fn guard(args: &[std::ffi::OsString]) -> Option<i32> {
    let env = Env::from_process()?;

    if route(GUARD, args) != Route::Rust {
        return None;
    }
    let words: Vec<String> = args
        .iter()
        .skip(1)
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())?;
    let meta = env.meta();
    let config_file = env.root.join("config.yml");
    let tab = std::env::var("OVERBRIDGE_TAB").ok();
    let who = ob_guardprop::caller(
        &env.root,
        &meta,
        &env.cwd,
        env.name.as_deref(),
        tab.as_deref(),
    );
    let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let reply = ob_guardprop::run(
        &words,
        &ob_guardprop::Env {
            meta: &meta,
            config_file: &config_file,
            now_ms,
            ws: who.ws.as_deref(),
            admin: who.admin,
            under_agent: ob_proc::under_agent(),
            interactive: terminal,
            confirm: ask,
            new_id: ob_guardprop::random_id,
        },
    )?;

    // a closed stream cannot be reported anywhere, and the exit code is what the caller reads
    write!(std::io::stdout(), "{}", reply.stdout).unwrap_or_default();
    write!(std::io::stderr(), "{}", reply.stderr).unwrap_or_default();
    std::io::stdout().flush().unwrap_or_default();

    Some(reply.code)
}

/// Run `propose` in Rust: the exit code, or None to run the TypeScript CLI (nothing was printed).
fn propose(args: &[std::ffi::OsString]) -> Handled {
    let env = Env::from_process()?;

    if route(PROPOSE, args) != Route::Rust {
        return None;
    }
    let words: Vec<String> = args
        .iter()
        .skip(1)
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    let meta = env.meta();
    let tab = std::env::var("OVERBRIDGE_TAB")
        .ok()
        .filter(|name| !name.is_empty());
    let ws = env.name.as_deref().or(tab.as_deref()).unwrap_or("adhoc");
    let ws_dir = env.root.join(ws);
    let read_file = |path: &std::path::Path| std::fs::read_to_string(path).ok();
    let var = |key: &str| std::env::var(key).ok();
    let mux = ob_life::tmux(&var, None);
    let own = std::env::var("OVERBRIDGE_SELF")
        .ok()
        .filter(|own| !own.is_empty())
        .map_or_else(
            || {
                vec![std::env::current_exe().map_or_else(
                    |_unknown| "ob".to_owned(),
                    |path| path.to_string_lossy().into_owned(),
                )]
            },
            |own| own.split(' ').map(str::to_owned).collect(),
        );
    let api = obd_api();
    let pane_open = || api.as_ref().and_then(|api| ob_life::propose_open(api, ws));
    let open = || {
        if api.is_none() {
            return Some(
                "the review pane needs the daemon: start it with `overbridge serve`".to_owned(),
            );
        }

        ob_propose::show_review(
            ws,
            &mux,
            &own,
            if ws_dir.exists() { &ws_dir } else { &env.cwd },
            pane_open().unwrap_or(false),
        )
    };
    let now_ms = || epoch_ms();
    let pause = |wait: std::time::Duration| {
        use ob_fs::Pace as _;

        ob_fs::SystemPace.pause(wait);
    };
    let clock = ob_propose::Clock {
        pid: std::process::id(),
        now_ms: &now_ms,
        pane_open: &pane_open,
        pause: &pause,
        open: &open,
    };
    let reply = ob_propose::run(
        &words,
        &ob_propose::Env {
            meta: &meta,
            ws,
            cwd: &env.cwd,
            ws_dir: Some(&ws_dir),
            repo_root: &ob_propose::repo_root,
            apply: &|dir, diff, mode| ob_propose::apply_diff(dir, diff, mode),
            read_file: &read_file,
            clock: &clock,
        },
    )?;

    // a closed stream cannot be reported anywhere, and the exit code is what the caller reads
    write!(std::io::stdout(), "{}", reply.stdout).unwrap_or_default();
    write!(std::io::stderr(), "{}", reply.stderr).unwrap_or_default();

    Some(reply.code)
}

/// The program that runs overbridge in the panes: `OVERBRIDGE_SELF` split on spaces, else this executable.
fn own_command() -> Vec<String> {
    std::env::var("OVERBRIDGE_SELF")
        .ok()
        .filter(|own| !own.is_empty())
        .map_or_else(
            || {
                vec![std::env::current_exe().map_or_else(
                    |_unknown| "ob".to_owned(),
                    |path| path.to_string_lossy().into_owned(),
                )]
            },
            |own| own.split(' ').map(str::to_owned).collect(),
        )
}

/// What the daemon's answer means for the pane. The command it ran prints why it failed on stdout, so `output` stands in for an empty
/// `error`.
fn decided(sent: obd_client::Sent) -> Result<(), ob_propose_ui::DecideError> {
    use ob_propose_ui::DecideError;

    match sent {
        obd_client::Sent::Done(done) if done.status == ob_action::Status::Ok => Ok(()),
        obd_client::Sent::Done(done) => Err(DecideError::Failed(
            [done.error.trim(), done.output.trim()]
                .into_iter()
                .find(|why| !why.is_empty())
                .unwrap_or("the decision did not go through")
                .to_owned(),
        )),
        obd_client::Sent::Refused(refusal) => Err(DecideError::Refused(refusal.error)),
        obd_client::Sent::Indeterminate(why) => Err(DecideError::Indeterminate(why)),
        obd_client::Sent::Unreachable => Err(DecideError::Unreachable),
    }
}

/// The idempotency key of one press: the decision it names and the instant it was made.
fn press_key(ws: &str, id: u64, rev: u64, verdict: &str, pressed: u128) -> String {
    format!("{ws}:{id}:{rev}:{verdict}:{pressed}")
}

/// Asks the daemon to decide a proposal, as the person who holds its human token. With no daemon, no token or a refusal the
/// proposal stays pending and the error says why.
///
/// A refusal or an answer that never came is final: the daemon may have applied the diff, so the pane never repeats it and never decides locally.
fn decide_remote(
    client: &obd_client::Client,
    ws: &str,
    id: u64,
    rev: u64,
    action: &ob_propose_ui::Action,
) -> Result<(), ob_propose_ui::DecideError> {
    let (verdict, note) = match action {
        ob_propose_ui::Action::Approve => ("approve", None),
        ob_propose_ui::Action::Deny => ("deny", None),
        ob_propose_ui::Action::Edit => ("edit", None),
        ob_propose_ui::Action::Change(text) => ("change", Some(text.as_str())),
        ob_propose_ui::Action::None | ob_propose_ui::Action::Quit => return Ok(()),
    };
    let Some(token) = obd_client::human_token(client) else {
        return Err(ob_propose_ui::DecideError::NoToken);
    };
    let mut args = serde_json::Map::new();

    args.insert("workspace".to_owned(), ws.into());
    args.insert("id".to_owned(), id.into());
    args.insert("rev".to_owned(), rev.into());
    args.insert("verdict".to_owned(), verdict.into());

    if let Some(text) = note {
        args.insert("note".to_owned(), text.into());
    }

    // each press is its own request: the daemon answers a repeated key with the old answer and runs nothing
    let pressed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let key = press_key(ws, id, rev, verdict, pressed);
    let sent = obd_client::send_human_action(
        client,
        (&format!("tui-{}", std::process::id()), &key),
        ob_action::Action::ProposalDecide,
        args,
        &token,
    );

    decided(sent)
}

/// What `propose-ui` was asked: a workspace, `--pane`, `--hosted`, or the words of a `decide`.
struct ProposeArgs {
    named: Option<String>,
    pane: bool,
    hosted_here: bool,
    decision: Vec<String>,
}

/// The options of `propose-ui` after its first word; none for one it does not know.
fn propose_args(words: &[String], deciding: bool) -> Option<ProposeArgs> {
    let mut parsed = ProposeArgs {
        named: None,
        pane: false,
        hosted_here: false,
        decision: Vec::new(),
    };
    let mut rest = words.iter().skip(usize::from(deciding));

    while let Some(word) = rest.next() {
        match word.as_str() {
            "--pane" if !deciding => parsed.pane = true,
            "--hosted" if !deciding => parsed.hosted_here = true,
            "--ws" => parsed.named = Some(rest.next()?.clone()),
            other if deciding && !other.starts_with("--ws=") => {
                parsed.decision.push(other.to_owned());
            }
            other => parsed.named = Some(other.strip_prefix("--ws=")?.to_owned()),
        }
    }

    Some(parsed)
}

/// Show the review pane of `ws` as a session of obd, until it ends; false when there is no daemon to host it.
///
/// obd runs the pane, so it is the daemon that knows the pane is open; this process only shows it.
fn host_review(env: &Env, ws: &str) -> bool {
    let hosted = obd_api().and_then(|api| {
        let mut launch = own_command();

        launch.extend(["propose-ui", "--ws", ws, "--hosted"].map(str::to_owned));

        let vars = std::env::vars().collect();

        ob_life::host_propose(&api, ws, &launch, &env.cwd, &vars)
    });

    if let Some(code) = hosted.filter(|code| *code != 0) {
        writeln!(
            std::io::stderr(),
            "overbridge: the review pane ended with exit code {code}"
        )
        .unwrap_or_default();
    }

    if hosted.is_none() {
        writeln!(
            std::io::stderr(),
            "overbridge: the review pane needs the daemon: start it with `overbridge serve`"
        )
        .unwrap_or_default();
    }

    hosted.is_some()
}

/// Run `propose-ui` in Rust: the review pane. With `--pane` the process becomes the diff pane again when the review closes.
fn propose_ui(args: &[std::ffi::OsString]) -> Handled {
    let env = Env::from_process()?;

    if route(PROPOSE_UI, args) != Route::Rust {
        return None;
    }
    let words: Vec<String> = args
        .iter()
        .skip(1)
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    let deciding = words.first().is_some_and(|word| word == "decide");
    let ProposeArgs {
        named,
        pane,
        hosted_here,
        decision,
    } = propose_args(&words, deciding)?;

    let tab = std::env::var("OVERBRIDGE_TAB")
        .ok()
        .filter(|name| !name.is_empty());
    let ws = named
        .or_else(|| env.name.clone())
        .or(tab)
        .unwrap_or_else(|| "adhoc".to_owned());
    let meta = env.meta();
    let mux = ob_life::tmux(&|key: &str| std::env::var(key).ok(), None);
    let alive = |pid: u32| {
        rustix::process::Pid::from_raw(i32::try_from(pid).unwrap_or(0))
            .is_some_and(|target| rustix::process::test_kill_process(target).is_ok())
    };
    let type_text = |text: &str| {
        if !ob_fs::inbox::hooked(&meta, &ws) {
            return ob_propose::type_into(&ws, &mux, text);
        }
        let notice = ob_fs::inbox::Notice::Proposal;

        ob_fs::inbox::push(&meta, &ws, notice, text, &ob_fs::SystemPace)
    };
    let apply = |dir: &std::path::Path, diff: &str, mode| ob_propose::apply_diff(dir, diff, mode);

    let client = obd_client::Client::from_env(
        |key| std::env::var(key).ok(),
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        Vec::new(),
        std::time::SystemTime::now(),
    );
    let remote = |id: u64, rev: u64, action: &ob_propose_ui::Action| {
        decide_remote(&client, &ws, id, rev, action)
    };

    if deciding {
        let edit = |_file: &std::path::Path, _line: u64| None;
        let deps = ob_propose_ui::ActDeps {
            meta: &meta,
            ws: &ws,
            apply: &apply,
            edit: &edit,
            alive: &alive,
            type_text: &type_text,
        };
        let (text, code) = match ob_propose_ui::decide(&deps, &decision) {
            Ok(status) => (status, 0),
            Err(why) => (why, 1),
        };

        // a closed stream cannot be reported anywhere, and the exit code is what the caller reads
        writeln!(std::io::stdout(), "{text}").unwrap_or_default();

        return Some(code);
    }

    if hosted_here {
        ob_propose_ui::review_pane(&ob_propose_ui::Pane {
            meta: &meta,
            ws: &ws,
            remote: &remote,
        });

        return Some(0);
    }

    if !host_review(&env, &ws) {
        return Some(1);
    }

    if pane {
        let own = own_command();
        let (program, lead) = own.split_first()?;
        let failed = Command::new(program)
            .args(lead)
            .args(["diff", "pane", "--ws", &ws])
            .exec();

        writeln!(
            std::io::stderr(),
            "overbridge: cannot run the diff pane: {failed}"
        )
        .unwrap_or_default();

        return Some(1);
    }

    Some(0)
}

/// The overbridge package: `OVERBRIDGE_PACKAGE`, else the folder above this binary or the `overbridge` command that holds a plugin marketplace.
fn package_dir() -> Option<std::path::PathBuf> {
    if let Some(dir) = std::env::var_os("OVERBRIDGE_PACKAGE").filter(|dir| !dir.is_empty()) {
        return Some(dir.into());
    }
    let on_path = || {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|dir| dir.join("overbridge"))
            .find(|file| file.is_file())
    };
    let program = std::env::current_exe().ok().into_iter().chain(on_path());

    program
        .filter_map(|file| std::fs::canonicalize(file).ok())
        .find_map(|real| {
            real.ancestors()
                .find(|dir| dir.join(".claude-plugin/marketplace.json").is_file())
                .map(std::path::Path::to_path_buf)
        })
}

/// Run `mods` or `upgrade` in Rust: the exit code, or None when the words are not `mods` or `upgrade`. The TypeScript CLI no longer has
/// either command, so every failure past the route is worded here.
fn mods(args: &[std::ffi::OsString]) -> Option<i32> {
    if route(MODS, args) != Route::Rust {
        return None;
    }
    // a closed stream cannot be reported anywhere, and the exit code is what the caller reads
    let out = |line: &str| writeln!(std::io::stdout(), "{line}").unwrap_or_default();
    let err = |line: &str| writeln!(std::io::stderr(), "{line}").unwrap_or_default();
    let refuse = |message: &str| {
        err(&format!("overbridge: {message}"));
        Some(1)
    };
    let Some(env) = Env::from_process() else {
        return refuse("cannot find the workspaces root");
    };
    let Some(words) = args
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<Vec<String>>>()
    else {
        return refuse("an argument is not valid text");
    };
    let Some(home) = std::env::var_os("HOME") else {
        return refuse("HOME is not set");
    };
    let Some(exe) = std::env::current_exe().ok() else {
        return refuse("cannot find the running program");
    };
    let ctx = ob_mods::Ctx {
        root: env.root,
        home: home.into(),
        claude_config: std::env::var("CLAUDE_CONFIG_DIR").ok(),
        package: package_dir(),
        under_claude: ob_proc::under_agent(),
        cli: vec![exe.to_string_lossy().into_owned()],
        now_ms: epoch_ms(),
    };

    Some(ob_mods::run(
        &ctx,
        &ob_mods::System,
        &ob_mods::Io {
            out: &out,
            err: &err,
        },
        &words,
    ))
}

/// Run a work-item command in Rust: the exit code, or None to run the TypeScript CLI (nothing was printed).
fn work(args: &[std::ffi::OsString]) -> Option<i32> {
    let env = Env::from_process()?;

    if route(WORK, args) != Route::Rust {
        return None;
    }
    let words: Vec<String> = args
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())?;
    let (mut stdout, mut stderr) = (std::io::stdout(), std::io::stderr());
    let server = Daemon(obd_client::Client::from_env(
        |key| std::env::var(key).ok(),
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        Vec::new(),
        std::time::SystemTime::now(),
    ));
    let mut serve = || {
        let exit = ob_work::run_with(
            &env,
            &words,
            &server,
            &mut ob_work::Io {
                now_ms,
                out: &mut stdout,
                err: &mut stderr,
            },
        );

        match exit {
            ob_work::Exit::Code(code) => Some(code),
            ob_work::Exit::Fallback => None,
        }
    };
    // a periodic child records its own job row, as the TypeScript CLI did; a fallback records its own
    let job = if words == ["silence", "refresh"] {
        Some("mention-scan")
    } else if words.starts_with(&["decorators".to_owned(), "run".to_owned()]) {
        Some("decorators")
    } else {
        None
    };
    let code = if let Some(job) = job {
        ob_job::timed(
            &env.meta(),
            job,
            epoch_ms,
            |entry| {
                // a closed stderr cannot be reported anywhere
                writeln!(
                    std::io::stderr(),
                    "overbridge: could not record the job: {entry}"
                )
                .unwrap_or_default();
            },
            serve,
        )
    } else {
        serve()
    };
    std::io::stdout().flush().unwrap_or_default();

    code
}

/// Run a command the daemon owns in Rust: the exit code, or None to run the TypeScript CLI (nothing was printed).
fn daemon_command(args: &[std::ffi::OsString]) -> Option<i32> {
    if route(DAEMON, args) != Route::Rust {
        return None;
    }
    // the TypeScript CLI no longer has these commands, so a failure here is reported, never handed over
    let refuse = |why: &str| {
        // a closed stderr cannot be reported anywhere
        writeln!(std::io::stderr(), "overbridge: {why}").unwrap_or_default();

        Some(1)
    };
    let Some(env) = Env::from_process() else {
        return refuse("cannot resolve the workspaces root or this workspace's name");
    };
    let Some(words) = args
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<Vec<String>>>()
    else {
        return refuse("an argument is not valid UTF-8");
    };
    let (mut stdout, mut stderr) = (std::io::stdout(), std::io::stderr());
    let exit = obd_cmd::run(
        &env,
        &words,
        &mut obd_cmd::Io {
            now_ms: epoch_ms(),
            out: &mut stdout,
            err: &mut stderr,
        },
    );
    std::io::stdout().flush().unwrap_or_default();

    match exit {
        obd_cmd::Exit::Code(code) => Some(code),
        obd_cmd::Exit::Fallback => refuse("this command is served by ob only and could not run"),
    }
}

/// `server` and `serve`: the exit code, or None for a word this binary does not serve.
fn server_command(args: &[std::ffi::OsString]) -> Option<i32> {
    if route(SERVER, args) != Route::Rust {
        return None;
    }
    // the TypeScript CLI no longer has these commands, so a failure here is reported, never handed over
    let refuse = |why: &str| {
        // a closed stderr cannot be reported anywhere
        writeln!(std::io::stderr(), "overbridge: {why}").unwrap_or_default();

        Some(1)
    };
    let words: Option<Vec<&str>> = args.iter().map(|word| word.to_str()).collect();
    let Some(words) = words else {
        return refuse("an argument is not valid UTF-8");
    };
    let (command, rest) = words.split_first()?;
    let done = if *command == "serve" {
        obd_client::serve(rest)
    } else {
        obd_client::server(rest, &mut std::io::stdout())
    };
    std::io::stdout().flush().unwrap_or_default();

    match done {
        Ok(code) => Some(code),
        Err(why) => refuse(&why.to_string()),
    }
}

/// The running server, over its socket: a read that finds none is the command's own to answer.
struct Daemon(obd_client::Client);

impl ob_work::Server for Daemon {
    fn post(&self, path: &str, body: &str) -> Option<(u16, String)> {
        self.0
            .call(
                "POST",
                path,
                &obd_client::CallOptions {
                    timeout: Some(std::time::Duration::from_secs(
                        if path == "/refresh/silence" { 180 } else { 60 },
                    )),
                    body: Some(body.to_owned()),
                },
            )
            .map(|result| (result.status, result.body))
    }

    fn get(&self, path: &str) -> Option<(u16, String)> {
        self.0
            .call(
                "GET",
                path,
                &obd_client::CallOptions {
                    timeout: Some(std::time::Duration::from_secs(
                        if path.starts_with("/pr-context") {
                            120
                        } else {
                            60
                        },
                    )),
                    body: None,
                },
            )
            .map(|result| (result.status, result.body))
    }
}

/// What a ported command did when Rust answered it.
enum Native {
    /// It printed `text` to stdout and `notes` to stderr.
    Printed { text: String, notes: String },
    /// It failed with this message.
    Failed(String),
}

/// What a ported command prints, or the message it fails with, when Rust can answer it; None runs the TypeScript CLI.
fn native(args: &[std::ffi::OsString]) -> Option<Native> {
    let words: Vec<String> = args
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;

    if let [first, rest @ ..] = words.as_slice()
        && first == "native-tools"
    {
        let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
        return Some(match ob_cli::native_tools::run(&rest) {
            Ok(text) => Native::Printed {
                text,
                notes: String::new(),
            },
            Err(failure) => Native::Failed(failure.to_string()),
        });
    }

    let env = Env::from_process()?;

    if route(PORTED, args) != Route::Rust {
        return None;
    }

    match ob_cli::run_with_sections(&env, &GitCli, &words, &ob::sections::registry()) {
        Outcome::Done(text) => Some(Native::Printed {
            text,
            notes: String::new(),
        }),
        Outcome::Logged { stdout, stderr } => Some(Native::Printed {
            text: stdout,
            notes: stderr,
        }),
        Outcome::Failed(message) => Some(Native::Failed(message)),
        Outcome::Fallback => None,
    }
}

/// `ob skills ...`: the exit code, or None when `args` is not `skills`. Once it is, it always exits.
fn skills(args: &[std::ffi::OsString]) -> Option<i32> {
    if args.first()? != "skills" {
        return None;
    }
    let words: Option<Vec<&str>> = args.iter().skip(1).map(|left| left.to_str()).collect();
    let cwd = std::env::current_dir().ok();
    let (mut stdout, mut stderr) = (std::io::stdout(), std::io::stderr());
    let code = if let (Some(words), Some(cwd)) = (words, cwd) {
        ob_work::skills_lint(&cwd, &words, &mut stdout, &mut stderr)
    } else {
        // a closed stderr cannot be reported anywhere
        writeln!(
            stderr,
            "overbridge: cannot read the arguments or the current folder"
        )
        .unwrap_or_default();
        1
    };
    stdout.flush().unwrap_or_default();

    Some(code)
}

/// `ob history ...`: stdout, stderr and the exit code, or None when `args` is not `history`. Once it is, it always exits.
fn history(args: &[std::ffi::OsString]) -> Option<i32> {
    served(args, "history", ob_history_native::serve_cli)
}

/// `ob stats export ...`: as `history`; an export has no TypeScript command to fall back to.
fn stats(args: &[std::ffi::OsString]) -> Option<i32> {
    if args.get(1)? != "export" {
        return None;
    }
    served(args, "stats", ob_history_native::serve_export_cli)
}

/// Run a command `ob_history_native` answers: its stdout, stderr and exit code, or None when `args` does not start with `name`.
fn served(
    args: &[std::ffi::OsString],
    name: &str,
    serve: fn(&[String], &std::path::Path) -> ob_history_native::Served,
) -> Option<i32> {
    if args.first()? != name {
        return None;
    }
    let fail = |message: &str| {
        // a closed stderr cannot be reported anywhere
        writeln!(std::io::stderr(), "overbridge: {message}").unwrap_or_default();
        Some(1)
    };
    let Some(env) = Env::from_process() else {
        return fail("cannot find the overbridge root");
    };
    let Some(words) = args
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<Vec<String>>>()
    else {
        return fail("arguments must be valid UTF-8");
    };
    let served = serve(&words, &env.meta());
    let mut stdout = std::io::stdout();

    // a closed pipe cannot be reported anywhere
    stdout.write_all(served.out.as_bytes()).unwrap_or_default();
    stdout.flush().unwrap_or_default();
    std::io::stderr()
        .write_all(served.err.as_bytes())
        .unwrap_or_default();

    Some(served.code)
}

#[cfg(test)]
mod proposal_decision_tests {
    use ob_propose_ui::DecideError;

    use super::{decided, press_key};

    fn done(error: &str, output: &str) -> obd_client::Sent {
        obd_client::Sent::Done(ob_action::Response {
            id: "act-1".to_owned(),
            status: ob_action::Status::Failed,
            output: output.to_owned(),
            error: error.to_owned(),
        })
    }

    #[test]
    fn a_press_is_keyed_by_its_decision_and_instant() {
        assert_eq!(press_key("w1", 1, 0, "approve", 7), "w1:1:0:approve:7");
    }

    #[test]
    fn a_failed_decision_keeps_its_reason() {
        assert_eq!(
            [
                decided(done("boom", "")),
                decided(done("", "already decided\n")),
                decided(done("", "")),
                decided(obd_client::Sent::Unreachable),
            ],
            [
                Err(DecideError::Failed("boom".to_owned())),
                Err(DecideError::Failed("already decided".to_owned())),
                Err(DecideError::Failed(
                    "the decision did not go through".to_owned()
                )),
                Err(DecideError::Unreachable),
            ]
        );
    }
}
