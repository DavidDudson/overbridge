//! `ob-hook`: the agent hook, the guard and the subagent gate for Claude.

use std::cell::OnceCell;
use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_fs::{Pace as _, SystemPace};
use ob_hook::dispatch::{Route, route};
use ob_hook::providers::PROVIDERS;
use ob_hook::{Env, Ports, Timer, run};
use obd_client::{CallOptions, Client, NotifyOptions};
use serde_json::Value;

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|data| u64::try_from(data.as_millis()).ok())
        .unwrap_or(0)
}

/// `ob-hook agent-gate [--wait-seconds <n>]`: the subagent gate.
fn agent_gate(env: &Env, args: &[String]) -> ExitCode {
    let mut timer = Timer::start();
    let mut raw = Vec::new();

    timer.run("stdin", || drop(std::io::stdin().read_to_end(&mut raw)));

    let outcome = ob_hook::agent_gate::run_hook(
        env,
        args,
        &String::from_utf8_lossy(&raw),
        &ob_hook::agent_gate::Ports {
            now: &now_ms,
            sleep: &|ms| SystemPace.pause(Duration::from_millis(ms)),
            cpu: &ob_hook::system_sample,
            cores: ob_hook::system_cores(),
            pid: std::process::id(),
        },
        &mut timer,
    );

    if let Some(text) = outcome.stdout {
        drop(writeln!(std::io::stdout(), "{text}"));
    }

    if let Some(text) = outcome.stderr {
        drop(writeln!(std::io::stderr(), "{text}"));
    }

    ExitCode::from(outcome.code)
}

/// `ob-hook inbox-wait`: the `asyncRewake` hook. Exits 2 with the events on stderr when some arrive.
fn inbox_wait(env: &Env, args: &[String]) -> ExitCode {
    let mut raw = Vec::new();

    drop(std::io::stdin().read_to_end(&mut raw));

    let own = std::process::id();
    let (Some(ws), Some(claude)) = (env.ws(), ob_hook::claude_ancestor(own)) else {
        return ExitCode::SUCCESS;
    };
    let meta = env.meta();
    // a subagent's call must not become the session's waiter, and a tool call leaves a live one alone
    let input = serde_json::from_slice::<Value>(&raw).unwrap_or_default();
    let subagent = input.get("agent_id").is_some();
    let only_if_none = args.iter().any(|arg| arg == "--if-none");

    if !subagent {
        // who the agent is, so a session that dies can be told from one that runs
        drop(ob_fs::owed::set_owner(
            &meta,
            ws,
            claude,
            &ob_fs::owed::boot_id(),
        ));
    }
    if subagent
        || (only_if_none && ob_hook::inbox::held(&meta, ws, &|pid| ob_fs::liveness::pid_alive(pid)))
    {
        return ExitCode::SUCCESS;
    }
    let start_turn = || {
        ob_hook::woken(&meta, ws, now_ms());
        drop(ob_turn::snapshot::record(
            &meta,
            &env.root.join(ws),
            ws,
            (i64::try_from(now_ms()).unwrap_or(i64::MAX), None),
            &ob_turn::snapshot::Options::from_env(),
        ));
    };
    let waiting = ob_hook::inbox::Waiter {
        meta: &meta,
        ws,
        own,
        turn_ended: input.get("hook_event_name").and_then(Value::as_str) == Some("Stop"),
        alive: &|| ob_fs::liveness::pid_alive(claude),
        now: &now_ms,
        start_turn: &start_turn,
    };
    let Some(events) = ob_hook::inbox::wait(&waiting, &SystemPace) else {
        return ExitCode::SUCCESS;
    };
    drop(writeln!(std::io::stderr(), "{events}"));

    ExitCode::from(2)
}

/// `ob-hook permission-gate`: the `PermissionRequest` hook that routes a prompt to the @requests inbox.
fn permission_gate(env: &Env) -> ExitCode {
    let Ok(layers) =
        ob_config::load_root_layers(&env.root.join("config.yml"), PROVIDERS.vocabulary())
    else {
        return ExitCode::SUCCESS;
    };
    let settings = ob_hook::permission_gate::Settings::from_json(&layers.to_json()["request"]);
    let mut raw = Vec::new();

    drop(std::io::stdin().read_to_end(&mut raw));

    let ports = ob_hook::permission_gate::Ports {
        now: &now_ms,
        sleep: &|ms| SystemPace.pause(Duration::from_millis(ms)),
    };

    if let Some(text) =
        ob_hook::permission_gate::run_hook(env, &settings, &String::from_utf8_lossy(&raw), &ports)
    {
        drop(writeln!(std::io::stdout(), "{text}"));
    }

    ExitCode::SUCCESS
}

/// Grace past the requested bound for the daemon: the socket round trip and the file read.
const DIAGNOSTICS_SLACK: Duration = Duration::from_millis(150);

/// Run `f` with the real ports: the clock, the server client and the refresh spawner.
fn with_ports<Output>(
    env: &Env,
    home: &std::path::Path,
    file: impl FnOnce(&Ports<'_>) -> Output,
) -> Output {
    let serve: Vec<String> = env
        .self_cmd
        .iter()
        .cloned()
        .chain(["serve".to_owned()])
        .collect();
    let client = Client::from_env(
        var,
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
        serve,
        SystemTime::now(),
    );
    let post = |path: &str| {
        client
            .call(
                "POST",
                path,
                &CallOptions {
                    timeout: Some(Duration::from_millis(800)),
                    body: None,
                },
            )
            .is_some()
    };
    let diagnostics = |body: &str, bound_ms: u64| {
        let reply = client.call(
            "POST",
            "/lsp/diagnostics",
            &CallOptions {
                timeout: Some(Duration::from_millis(bound_ms).saturating_add(DIAGNOSTICS_SLACK)),
                body: Some(body.to_owned()),
            },
        )?;

        (reply.status == 200).then_some(reply.body)
    };
    let notify = |ws: &str| client.notify_refresh(ws, &NotifyOptions::default());
    let spawn = |ws: &str| ob_hook::spawn_refresh(&env.self_cmd, ws, home);
    // the process table is read once a run: a `Stop` asks both for its task hold and for its card
    let shells = OnceCell::new();
    let background = || {
        shells
            .get_or_init(|| {
                ob_hook::background_shells(
                    std::process::id(),
                    env.bg_scope == ob_hook::BgScope::Parent,
                )
            })
            .clone()
    };

    file(&Ports {
        now: &now_ms,
        post: &post,
        notify_refresh: &notify,
        spawn_refresh: &spawn,
        background: &background,
        diagnostics: &diagnostics,
    })
}

/// The guard gives up after this long: shorter than the hook's timeout, past which the agent would run the call unchecked.
const GUARD_DEADLINE: Duration = Duration::from_secs(20);

/// `ob-hook guard [--record]`: the `PreToolUse` guard.
fn guard(env: &Env, home: &std::path::Path, args: &[String]) -> ExitCode {
    let mut timer = Timer::start();
    let mut raw = Vec::new();

    timer.run("stdin", || drop(std::io::stdin().read_to_end(&mut raw)));

    // sessions started for agy before it was dropped still call this; agy reads the deny, so nothing runs unguarded
    if args.iter().any(|arg| arg == "--agy") {
        let deny = serde_json::json!({ "decision": "deny", "reason": "overbridge no longer runs agy. Close this session" });
        drop(writeln!(std::io::stdout(), "{deny}"));

        return ExitCode::SUCCESS;
    }

    let text = String::from_utf8_lossy(&raw).into_owned();
    let tool = serde_json::from_str::<Value>(&text).ok().and_then(|value| {
        value
            .get("tool_name")
            .and_then(Value::as_str)
            .map(str::to_owned)
    });
    let record = args.iter().any(|arg| arg == "--record");
    let (sender, receiver) = mpsc::channel();
    let (worker_env, worker_home) = (env.clone(), home.to_path_buf());

    // a worker decides so the deadline can answer without it; it dies with the process when main returns
    std::thread::spawn(move || {
        let outcome = with_ports(&worker_env, &worker_home, |ports| {
            ob_hook::guard::execute(
                &worker_env,
                &ob_hook::guard::Call { raw: &text, record },
                &var,
                ports,
                &mut timer,
            )
        });

        drop(sender.send(outcome));
    });

    let outcome = match receiver.recv_timeout(GUARD_DEADLINE) {
        Ok(outcome) => outcome,
        Err(RecvTimeoutError::Timeout) => ob_hook::guard::timed_out(tool.as_deref()),
        Err(RecvTimeoutError::Disconnected) => ob_hook::guard::Outcome {
            code: 2,
            stdout: None,
            stderr: Some(
                "overbridge guard: internal error, the guard stopped without an answer. Blocking to be safe"
                    .to_owned(),
            ),
        },
    };

    emit(&outcome);

    ExitCode::from(outcome.code)
}

fn emit(outcome: &ob_hook::guard::Outcome) {
    if let Some(text) = &outcome.stdout {
        drop(writeln!(std::io::stdout(), "{text}"));
    }

    if let Some(text) = &outcome.stderr {
        drop(writeln!(std::io::stderr(), "{text}"));
    }
}

/// `None` when the payload is not a JSON object.
fn hook_input(raw: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Value>(raw)
        .ok()
        .filter(Value::is_object)
}

/// Only the guard and the gate hook `PreToolUse`, and both pass arguments.
const ARGS_DROPPED: &str = "overbridge guard: this Claude Code dropped the hook's arguments, so the guard cannot run. Blocking to be safe: update Claude Code to 2.1.139 or later";

/// `ob-hook [hook]`: record one hook event. An event this binary does not know is dropped.
fn hook(env: &Env, home: &std::path::Path, bare: bool) -> ExitCode {
    let mut raw = Vec::new();

    drop(std::io::stdin().read_to_end(&mut raw));

    let input = hook_input(&raw);

    if bare
        && input
            .as_ref()
            .is_some_and(|input| input["hook_event_name"] == "PreToolUse")
    {
        drop(writeln!(std::io::stderr(), "{ARGS_DROPPED}"));

        return ExitCode::from(2);
    }

    let reply = input
        .filter(|input| route(input) == Route::Handle)
        .and_then(|input| {
            with_ports(env, home, |ports| {
                run(env, &input, ports, &mut Timer::start())
            })
        });

    if let Some(reply) = reply {
        drop(writeln!(std::io::stdout(), "{}", reply.to_json()));
    }

    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let home = var("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let env = Env::from_vars(&var, &home);

    match argv.split_first().map(|(arg, rest)| (arg.as_str(), rest)) {
        Some(("agent-gate", rest)) => agent_gate(&env, rest),
        Some(("permission-gate", _)) => permission_gate(&env),
        Some(("inbox-wait", rest)) => inbox_wait(&env, rest),
        Some(("guard", rest)) => guard(&env, &home, rest),
        None => hook(&env, &home, true),
        _ => hook(&env, &home, false),
    }
}
