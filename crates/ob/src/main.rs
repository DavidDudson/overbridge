//! `ob`: runs every command in Rust, an external `overbridge-<name>` from `PATH` when no command owns the name.

use std::io::{BufRead as _, IsTerminal as _, Write as _};
use std::os::unix::process::CommandExt as _;
use std::process::Command;

use anyhow::{Context as _, Result};
use ob::{
    CLIENTS, DAEMON, EXPLORE, Front, GUARD, LIFE, MIGRATE, MODS, PERF, PORTED, PROPOSE, PROPOSE_UI,
    PRS, REQUEST, Route, SERVER, SIDEBAR, WORK, WORKLIST, front, is_mcp, migrates_first, route,
};
use ob_cli::{Env, GitCli, Outcome};
use ob_job::calls::CallRoute;

mod check_queue_cmd;
mod find_cmd;
mod history_serve;
mod sandbox_cmd;
mod top_cmd;
mod worklist_cmd;

/// None when the command is not this handler's own.
type Handled = Option<i32>;

fn rust_command(args: &[std::ffi::OsString]) -> Handled {
    let handlers: [fn(&[std::ffi::OsString]) -> Handled; 24] = [
        shell_command,
        check,
        work,
        life,
        request,
        check_queue,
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
        migrate,
        daemon_command,
        server_command,
        history,
        stats,
        skills,
        sandbox_cmd::run,
        find_cmd::run,
    ];

    handlers.iter().find_map(|handler| handler(args))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();

    if is_mcp(&args) {
        return ob_mcp::run_child(history_serve::serve).map_err(anyhow::Error::from);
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

    let args = fronted(args);
    let started = std::time::Instant::now();
    let meta = Env::from_process().map(|env| env.meta());

    if let Some(meta) = &meta {
        ob_meter::gh::init(&ob::caller_name(&args), meta);
    }

    if migrates_first(&args) {
        migrate_pending();
    }

    if let Some(code) = rust_command(&args) {
        note_call(&args, started, Some(CallRoute::Rust), Some(code));
        end_of_run(meta.as_deref());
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

            end_of_run(meta.as_deref());
            return written;
        }
        Some(Native::Failed(message)) => {
            // a closed stderr cannot be reported anywhere
            writeln!(std::io::stderr(), "overbridge: {message}").unwrap_or_default();
            note_call(&args, started, Some(CallRoute::Rust), Some(1));
            end_of_run(meta.as_deref());
            std::process::exit(1);
        }
        None => {}
    }

    let code = external_or_unknown(&args, started)?;

    write_spend(meta.as_deref());
    std::process::exit(code);
}

/// The command line to route, after [`front`]: a pane ends the process here.
#[expect(
    clippy::exit,
    reason = "a refused pane ends the process before routing"
)]
fn fronted(args: Vec<std::ffi::OsString>) -> Vec<std::ffi::OsString> {
    match front(&args, ob_proc::next_major()) {
        Front::Run => args,
        Front::Window => vec!["up".into()],
        Front::Pane => {
            // a closed stderr cannot be reported anywhere
            writeln!(
                std::io::stderr(),
                "overbridge: `{}` is a terminal pane, which the window replaces. Run `overbridge gui`",
                ob::caller_name(&args)
            )
            .unwrap_or_default();
            std::process::exit(1);
        }
        Front::Removed => {
            // a closed stderr cannot be reported anywhere
            writeln!(
                std::io::stderr(),
                "overbridge: `{}` was removed, and the window does its job. Run `overbridge gui`",
                ob::caller_name(&args)
            )
            .unwrap_or_default();
            std::process::exit(1);
        }
    }
}

fn end_of_run(meta: Option<&std::path::Path>) {
    write_spend(meta);
    report_io();
}

/// Writes what the command spent of GitHub's budgets for `history --by gh`.
fn write_spend(meta: Option<&std::path::Path>) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default();

    // the ledger is a report: a write that fails changes nothing about the command
    if let Some(meta) = meta {
        ob_job::append_spend(meta, ob_meter::gh::ledger(), now).unwrap_or_default();
    }
}

/// Tell the parent that asked (obd) what this process read, its reaped children included.
fn report_io() {
    let asked = std::env::var(ob_proc::io::IO_REPORT_ENV)
        .is_ok_and(|parent| parent == std::os::unix::process::parent_id().to_string());

    if asked {
        let line = ob_proc::io::report_line(ob_proc::io::Io::process());
        // a closed stderr cannot be reported anywhere
        writeln!(std::io::stderr(), "{line}").unwrap_or_default();
    }
}

/// git-style: runs `overbridge-<name>` from `PATH` for an unowned name, else refuses it with the help.
///
/// The exit code is the refusal's; an external replaces the process. It is told the root, how to call overbridge back and the workspace this process is bound to.
fn external_or_unknown(args: &[std::ffi::OsString], started: std::time::Instant) -> Result<i32> {
    let path = std::env::var("PATH").unwrap_or_default();
    let name = args
        .first()
        .map_or_default(|first| first.to_string_lossy().into_owned());

    let next_major = ob_proc::next_major();
    let Some(program) = args
        .first()
        .and_then(|first| first.to_str())
        .and_then(|first| ob_cli::help::external_command(first, &path, next_major))
    else {
        // a closed stderr cannot be reported anywhere
        writeln!(
            std::io::stderr(),
            "overbridge: {}",
            ob_cli::help::unknown(&name, &path, next_major)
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

fn epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Failures are reported here.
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

/// `check` reports what it cannot read itself.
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

        if let [first, second, ..] = all.as_slice()
            && first == "worklist"
            && second == "show"
        {
            return Some(show_worklist(&env));
        }
        let server = ob_cli::refresh::Server {
            fetch: &worklist_cmd::fetch,
            ready: &worklist_cmd::reach,
            hand: &worklist_cmd::hand,
            list: &worklist_cmd::old_list,
            hand_list: &worklist_cmd::hand_list,
            top: &worklist_cmd::old_top,
            hand_top: &worklist_cmd::hand_top,
            shared: ob_cli::shared_read::Shared {
                get: &worklist_cmd::shared_get,
                post: &worklist_cmd::shared_post,
            },
        };
        let mut serve = || match ob_cli::refresh::run(&env, &GitCli, &all, &server, &mut log) {
            ob_cli::refresh::Exit::Code(code) => Some(code),
            ob_cli::refresh::Exit::Fallback => None,
        };
        let Some(job) = ob_cli::refresh::job_of(&all) else {
            return serve();
        };

        // only a run served here records its job row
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
    let ob_check::Exit::Code(code) = ob_check::run(
        &env,
        &words,
        ob_check::Sources {
            vars: &vars,
            worklist: worklist_cmd::fetch,
        },
        &mut log,
        &mut stdout,
    );
    stdout.flush().unwrap_or_default();

    Some(code)
}

/// Whether `words` set the orchestrator's model or effort, which no agent may, also one that hides `CLAUDECODE`.
fn changes_the_orchestrator(words: &[String]) -> bool {
    matches!(words, [command, rest @ ..] if command == "model" && rest.len() > 1 && rest.iter().any(|word| word == "@root"))
}

/// None when not handled here (nothing was printed or changed).
fn life(args: &[std::ffi::OsString]) -> Option<i32> {
    let env = Env::from_process()?;

    if route(LIFE, args) != Route::Rust {
        return None;
    }
    let words: Vec<String> = args
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    if changes_the_orchestrator(&words) && ob_proc::under_agent() {
        drop(writeln!(
            std::io::stderr(),
            "overbridge: only the user can change the orchestrator's model or effort"
        ));
        return Some(1);
    }
    if let Some(code) = forward(&words) {
        return Some(code);
    }
    let (mut stdout, mut stderr) = (std::io::stdout(), std::io::stderr());
    let code = life_local(&env, &words, &mut stdout, &mut stderr);
    std::io::stdout().flush().unwrap_or_default();

    code
}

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
        words,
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
            before_window: &|| obd_client::replace_older(&mut std::io::stderr()),
            stdin: &|| {
                let mut text = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).unwrap_or_default();

                text
            },
        },
    )
}

/// The server trims a command's output, so its last line needs its newline back.
fn line_ended(text: &str) -> std::borrow::Cow<'_, str> {
    if text.is_empty() || text.ends_with('\n') {
        text.into()
    } else {
        format!("{text}\n").into()
    }
}

/// None runs the command here: the daemon is down or hosts no actions, or this process was started by the daemon
/// to run an action and would otherwise ask itself.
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
            write!(std::io::stdout(), "{}", line_ended(&done.output)).unwrap_or_default();
            write!(std::io::stderr(), "{}", line_ended(&done.error)).unwrap_or_default();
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
                "overbridge: {why}. The command may have run. Check before you repeat it"
            )
            .unwrap_or_default();

            Some(1)
        }
        obd_client::Sent::Unreachable => None,
    }
}

/// obd's session host, where `claude` runs the agent when asked and `rm` ends sessions; None when `OVERBRIDGE_NO_SERVER` is set.
fn obd_api() -> Option<ob_life::SocketApi> {
    if std::env::var("OVERBRIDGE_NO_SERVER").is_ok_and(|value| !value.is_empty()) {
        return None;
    }
    let client = host_client(|key| std::env::var(key).ok(), self_command());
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

/// The client that starts `<own> serve` when the session host does not answer.
fn host_client(var: impl Fn(&str) -> Option<String>, own: Vec<String>) -> obd_client::Client {
    let serve = own
        .into_iter()
        .chain(std::iter::once("serve".to_owned()))
        .collect();

    obd_client::Client::from_env(
        var,
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        serve,
        std::time::SystemTime::now(),
    )
}

/// Sent with the human token; `Unreachable` lets the pane decide itself. The key names the decision, so two frontends confirming the same request at
/// the same digest run it once.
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

fn check_queue(args: &[std::ffi::OsString]) -> Handled {
    let (first, rest) = args.split_first()?;
    if first != "check-queue" {
        return None;
    }
    let env = Env::from_process()?;
    let words: Vec<String> = rest
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();

    Some(check_queue_cmd::run(
        &env.root,
        &words,
        ob_proc::under_agent(),
    ))
}

/// None when the command is not `request`.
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

fn show_worklist(env: &Env) -> i32 {
    let written = match worklist_cmd::show(env) {
        Ok(text) => std::io::stdout().write_all(text.as_bytes()).is_ok(),
        Err(why) => {
            writeln!(std::io::stderr(), "overbridge: {why}").unwrap_or_default();

            false
        }
    };

    i32::from(!written)
}

/// None for another `worklist` command.
fn worklist(args: &[std::ffi::OsString]) -> Option<i32> {
    if route(WORKLIST, args) != Route::Rust || args.len() != 1 {
        return None;
    }
    let mut stderr = std::io::stderr();
    // no root is an error here, never a fall-through
    let Some(env) = Env::from_process() else {
        writeln!(stderr, "overbridge: cannot find the workspaces root").unwrap_or_default();

        return Some(1);
    };

    Some(ob_worklist_run::run(
        env,
        self_command(),
        worklist_cmd::fetch,
        worklist_cmd::lists,
        &mut stderr,
    ))
}

/// None for another command of `prs` or `reviews`.
fn prs_pane(args: &[std::ffi::OsString]) -> Option<i32> {
    if route(PRS, args) != Route::Rust || args.len() != 1 {
        return None;
    }

    let reviews = args.first().is_some_and(|word| word == "reviews");
    let mut stderr = std::io::stderr();
    // no root is an error here, never a fall-through
    let Some(env) = Env::from_process() else {
        writeln!(stderr, "overbridge: cannot find the workspaces root").unwrap_or_default();

        return Some(1);
    };
    let var = |key: &str| std::env::var(key).ok();
    let mux = ob_life::tmux(&var, None, &[]);

    Some(ob_prs_run::run(
        env,
        self_command(),
        &mux,
        ob_prs_run::Launch {
            reviews,
            fetch: worklist_cmd::fetch,
            list: worklist_cmd::list,
        },
        &mut stderr,
    ))
}

/// None when not handled here (nothing was printed or changed).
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
    let mux = ob_life::tmux(&var, None, &[]);
    let own = self_command();
    let mut stderr = std::io::stderr();

    ob_explore::run(
        &env,
        &words,
        &mut ob_explore::Io {
            mux: &mux,
            self_command: &own,
            err: &mut stderr,
            stop_apps: ob_work::stop_explore_apps,
        },
    )
}

struct PerfHost {
    client: obd_client::Client,
    meta: std::path::PathBuf,
    mux: Box<dyn ob_mux::Mux>,
    local: ob_perf_cmd::Local,
    checks: ob_checks::Disk,
}

impl PerfHost {
    fn get(&self, path: &str) -> Option<obd_client::Reply> {
        let opts = obd_client::CallOptions {
            timeout: Some(std::time::Duration::from_secs(20)),
            body: None,
        };

        self.client.call("GET", path, &opts)
    }

    fn fold(&mut self, force: bool) -> Result<(), String> {
        let now = ob_perf_cmd::Host::now_ms(self);
        let meta = &self.meta;

        self.local
            .refresh(now, force, || {
                ob_history_native::fold_perf(meta, &worklist_cmd::top).map_err(|why| why.0)
            })
            .map_err(|why| format!("perf views not rebuilt: {why}"))
    }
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
            Some(reply) if !matches!(reply.status, 409 | 503) => {
                ob_perf_cmd::refresh_outcome(reply.status, &reply.body)
            }
            _ => self.fold(force),
        }
    }

    fn perf(&mut self) -> Option<String> {
        let served = self
            .get("/view/perf")
            .map(|reply| (reply.status, reply.body));
        let now = ob_perf_cmd::Host::now_ms(self);
        let meta = &self.meta;

        self.local.views(served, now, || {
            ob_history_native::fold_perf(meta, &worklist_cmd::top).map_err(|why| why.0)
        })
    }

    fn checks(&mut self) -> &mut dyn ob_checks::Source {
        &mut self.checks
    }

    fn usage(&mut self) -> Option<String> {
        self.get("/view/usage")
            .filter(|reply| reply.status == 200)
            .map(|reply| reply.body)
    }

    fn focused(&self) -> bool {
        let view = ob_mux::view::read(&self.meta, self.mux.as_ref(), self.now_ms());

        ob_mux::view::is_focused("@perf", &view)
    }
}

fn owner_alive(pid: i64) -> bool {
    u32::try_from(pid).is_ok_and(ob_fs::liveness::pid_alive)
}

/// None when the environment or arguments are not the pane's.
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
        checks: ob_checks::Disk::new(meta.clone(), Box::new(owner_alive)),
        meta,
        mux: Box::new(ob_life::tmux(&var, None, &[])),
        local: ob_perf_cmd::Local::default(),
    };

    Some(match ob_perf_cmd::run(&mut host) {
        Ok(()) => 0,
        Err(err) => {
            writeln!(std::io::stderr(), "overbridge: perf: {err}").unwrap_or_default();

            1
        }
    })
}

/// None when not handled here.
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
    let mux = ob_life::tmux(&var, None, &[]);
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
            worklist: worklist_cmd::fetch,
            list: worklist_cmd::list,
            remove: &remove,
            machine: &top_cmd::machine_view,
            top: worklist_cmd::top,
            err: &mut stderr,
        },
    )
}

/// Begins removing `ws` in the background and leaves its tab; returns the words it was refused with. The `kill` cause discards unsaved work.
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
        top: &worklist_cmd::top,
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

/// None when the server is switched off.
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

/// A `GET /sweep`; the server is started (`<own> serve`) when none answers.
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

    let server = if client.disabled {
        ob::Server::Off
    } else {
        ob::Server::On
    };
    let duties = ob::pane_runs_duties(server, ob_proc::next_major());

    std::sync::Arc::new(move |timeout| {
        if duties {
            obd_client::sidebar_duties(timeout);
        } else {
            let _answered = client.owns_sweep(timeout);
        }
    })
}

/// The server's `next` action, run here only when no server takes it. Prints nothing: the pane owns the terminal.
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

/// `OVERBRIDGE_SELF`, else the executable itself.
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

/// Only a `y` is a yes.
fn ask(question: &str) -> bool {
    // a closed stdout cannot be reported anywhere, and no answer is a no
    write!(std::io::stdout(), "{question}").unwrap_or_default();
    std::io::stdout().flush().unwrap_or_default();
    let mut line = String::new();

    std::io::stdin().lock().read_line(&mut line).is_ok() && line.trim().eq_ignore_ascii_case("y")
}

/// None when not handled here (nothing was printed).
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

/// None when not handled here (nothing was printed).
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
    let mux = ob_life::tmux(&var, None, &[]);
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
    // from the next major release the window is the review surface: there is no pane to open or to watch close
    let window = ob_proc::next_major() && api.is_some();
    let pane_open = || {
        if window {
            return Some(true);
        }

        api.as_ref().and_then(|api| ob_life::propose_open(api, ws))
    };
    let open = || {
        if window {
            return None;
        }
        if api.is_none() {
            return Some(
                "the review pane needs the server. Start it with `overbridge serve`".to_owned(),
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
    let quote = |thread: &str| {
        ob_work::reply_quote(&env, ws, thread).map(|quoted| ob_propose::Quote {
            place: quoted.place,
            comments: quoted.comments,
        })
    };
    let proposed_reply = words
        .split_first()
        .filter(|(word, _)| *word == "reply")
        .map(|(_, rest)| ob_propose::reply(&meta, ws, rest, &quote));
    let reply = proposed_reply.or_else(|| {
        ob_propose::run(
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
        )
    })?;

    // a closed stream cannot be reported anywhere, and the exit code is what the caller reads
    write!(std::io::stdout(), "{}", reply.stdout).unwrap_or_default();
    write!(std::io::stderr(), "{}", reply.stderr).unwrap_or_default();

    Some(reply.code)
}

/// `OVERBRIDGE_SELF` split on spaces, else this executable.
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

/// The daemon's command prints why it failed on stdout, so `output` stands in for an empty `error`.
fn decided(sent: obd_client::Sent) -> Result<(), ob_propose_ui::DecideError> {
    use ob_propose_ui::DecideError;

    match sent {
        obd_client::Sent::Done(done) if done.status == ob_action::Status::Ok => Ok(()),
        obd_client::Sent::Done(done) => Err(DecideError::Failed(
            [done.error.trim(), done.output.trim()]
                .into_iter()
                .find(|why| !why.is_empty())
                .unwrap_or("the decision failed")
                .to_owned(),
        )),
        obd_client::Sent::Refused(refusal) => Err(DecideError::Refused(refusal.error)),
        obd_client::Sent::Indeterminate(why) => Err(DecideError::Indeterminate(why)),
        obd_client::Sent::Unreachable => Err(DecideError::Unreachable),
    }
}

fn press_key(ws: &str, id: u64, rev: u64, verdict: &str, pressed: u128) -> String {
    format!("{ws}:{id}:{rev}:{verdict}:{pressed}")
}

/// With no daemon, no token or a refusal the proposal stays pending.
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
        ob_propose_ui::Action::Rewrite(text) => ("rewrite", Some(text.as_str())),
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

struct ProposeArgs {
    named: Option<String>,
    pane: bool,
    hosted_here: bool,
    decision: Vec<String>,
}

/// None for an option it does not know.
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

/// False when there is no daemon to host it. obd runs the pane, so the daemon knows it is open.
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
            "overbridge: the review pane needs the server. Start it with `overbridge serve`"
        )
        .unwrap_or_default();
    }

    hosted.is_some()
}

/// With `--pane` the process becomes the diff pane again when the review closes.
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
    let alive = ob_fs::liveness::pid_alive;
    let type_text = |text: &str| {
        let notice = ob_fs::inbox::Notice::Proposal;

        ob_inbox::push(&meta, &ws, notice, text, &ob_fs::SystemPace)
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
        let send = |reply: &ob_propose::ReplyTarget| {
            ob_work::post_reply(
                &env,
                &meta,
                (&ws, epoch_ms()),
                ob_proc::under_agent(),
                (&reply.thread, &reply.body, &reply.seen),
            )
        };
        let deps = ob_propose_ui::ActDeps {
            meta: &meta,
            ws: &ws,
            apply: &apply,
            edit: &edit,
            alive: &alive,
            type_text: &type_text,
            send: &send,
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

fn package_dir() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok();

    ob_cli::package_dir(&|name| std::env::var(name).ok(), exe.as_deref())
}

/// An upgrade by a package manager (`nix flake update`) runs no command of ours, so the next one migrates.
fn migrate_pending() {
    let (Some(env), Some(home)) = (Env::from_process(), std::env::var_os("HOME")) else {
        return;
    };
    if !env.root.is_dir() {
        return;
    }
    // stderr, so a command's own output stays readable by a program; a closed one cannot be reported anywhere
    let say = |line: &str| writeln!(std::io::stderr(), "{line}").unwrap_or_default();

    ob_migrate::auto(
        &ob_migrate::Paths {
            root: env.root,
            home: home.into(),
        },
        ob_migrate::MIGRATIONS,
        ob_proc::next_major(),
        // a daemon's or a hook's child has no terminal, and may be acting for an agent
        || !std::io::stderr().is_terminal() || ob_proc::under_agent(),
        &ob_migrate::Io {
            out: &say,
            err: &say,
        },
    );
}

/// None when the words are not `migrate`.
fn migrate(args: &[std::ffi::OsString]) -> Option<i32> {
    if route(MIGRATE, args) != Route::Rust {
        return None;
    }
    // a closed stream cannot be reported anywhere, and the exit code is what the caller reads
    let out = |line: &str| writeln!(std::io::stdout(), "{line}").unwrap_or_default();
    let err = |line: &str| writeln!(std::io::stderr(), "{line}").unwrap_or_default();
    let home = std::env::var_os("HOME");
    let (Some(env), Some(home), Some(words)) = (
        Env::from_process(),
        home,
        args.iter()
            .map(|arg| arg.to_str().map(str::to_owned))
            .collect::<Option<Vec<String>>>(),
    ) else {
        err("overbridge: migrate needs a workspaces root, HOME and text arguments");

        return Some(1);
    };

    Some(ob_migrate::run(
        &ob_migrate::Paths {
            root: env.root,
            home: home.into(),
        },
        ob_migrate::Release {
            migrations: ob_migrate::MIGRATIONS,
            entries: ob_migrate::changelog::ENTRIES,
        },
        ob_migrate::Gates {
            next_major: ob_proc::next_major(),
            under_agent: ob_proc::under_agent(),
        },
        &ob_migrate::Io {
            out: &out,
            err: &err,
        },
        &words,
    ))
}

/// None when the words are neither; every failure past the route is reported here.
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
        exe: std::fs::canonicalize(&exe).unwrap_or(exe),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        now_ms: epoch_ms(),
    };

    if words.first().is_some_and(|word| word == "upgrade")
        && !ctx.under_claude
        && let Err(why) = ob_migrate::remember(&ctx.root, ob_migrate::changelog::ENTRIES)
    {
        err(&format!("overbridge: changelog not recorded: {why}"));
    }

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

/// None when not handled here (nothing was printed).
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
    // a periodic child records its own job row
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

fn stored_usage() -> Option<ob_proc::usage::Snapshot> {
    serde_json::from_value(top_cmd::usage_sample()?).ok()
}

/// None when not handled here (nothing was printed).
fn daemon_command(args: &[std::ffi::OsString]) -> Option<i32> {
    if route(DAEMON, args) != Route::Rust {
        return None;
    }
    // a failure here is reported, never handed over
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
        &stored_usage,
        (&top_cmd::machine_view, &top_cmd::top_views),
    );
    std::io::stdout().flush().unwrap_or_default();

    match exit {
        obd_cmd::Exit::Code(code) => Some(code),
        obd_cmd::Exit::Fallback => refuse("this command is served by ob only and could not run"),
    }
}

/// None for a word this binary does not serve.
fn server_command(args: &[std::ffi::OsString]) -> Option<i32> {
    if route(SERVER, args) != Route::Rust {
        return None;
    }
    // a failure here is reported, never handed over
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

/// A read that finds no server is the command's own to answer.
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

enum Native {
    /// `text` to stdout, `notes` to stderr.
    Printed {
        text: String,
        notes: String,
    },
    Failed(String),
}

/// None when not answered here.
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

/// None when `args` is not `skills`; once it is, it always exits.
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

/// None when `args` is not `history`; once it is, it always exits.
fn history(args: &[std::ffi::OsString]) -> Option<i32> {
    served(args, "history", history_serve::serve)
}

fn stats(args: &[std::ffi::OsString]) -> Option<i32> {
    if args.get(1)? != "export" {
        return None;
    }
    served(args, "stats", |argv, meta| {
        ob_history_native::serve_export_cli(argv, meta, &worklist_cmd::top)
    })
}

/// None when `args` does not start with `name`.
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
mod orchestrator_model_tests {
    use super::changes_the_orchestrator;

    #[test]
    fn only_setting_the_orchestrators_model_is_the_users() {
        let cases: [(&[&str], bool); 5] = [
            (&["model", "@root", "opus"], true),
            (&["model", "--effort", "low", "@root"], true),
            (&["model", "@root"], false),
            (&["model", "w1", "opus"], false),
            (&["tab", "@root", "opus"], false),
        ];

        for (words, expected) in cases {
            let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
            assert_eq!(changes_the_orchestrator(&words), expected, "{words:?}");
        }
    }
}

#[cfg(test)]
mod line_ended_tests {
    use super::line_ended;

    #[test]
    fn a_trimmed_output_gets_its_newline_back() {
        for (given, printed) in [("", ""), ("done", "done\n"), ("a\nb\n", "a\nb\n")] {
            assert_eq!(line_ended(given), printed);
        }
    }
}

#[cfg(test)]
mod host_client_tests {
    use super::host_client;

    #[test]
    fn a_silent_session_host_is_started_with_serve() -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().to_string_lossy().into_owned();
        let client = host_client(
            |key| (key == "OVERBRIDGE_ROOT").then(|| path.clone()),
            vec!["ob".to_owned()],
        );
        let mut spawned = Vec::new();

        let started = client.start_server(
            |cmd| {
                spawned = cmd.to_vec();
                Ok(())
            },
            std::time::SystemTime::now(),
        );

        assert_eq!((started, spawned.join(" ")), (true, "ob serve".to_owned()));

        Ok(())
    }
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
                Err(DecideError::Failed("the decision failed".to_owned())),
                Err(DecideError::Unreachable),
            ]
        );
    }
}
