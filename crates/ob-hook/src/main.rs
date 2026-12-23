//! `ob-hook`: the agent hook, the guard and the subagent gate for Claude and agy.

use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_fs::{Pace as _, SystemPace};
use ob_guard::Agent;
use ob_hook::agy::from_agy;
use ob_hook::dispatch::{Route, route};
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
    let (Some(ws), Some(claude)) = (env.name.as_deref(), ob_hook::claude_ancestor(own)) else {
        return ExitCode::SUCCESS;
    };
    let meta = env.meta();
    // a subagent's call must not become the session's waiter, and a tool call leaves a live one alone
    let subagent =
        serde_json::from_slice::<Value>(&raw).is_ok_and(|input| input.get("agent_id").is_some());
    let only_if_none = args.iter().any(|arg| arg == "--if-none");

    if subagent || (only_if_none && ob_hook::inbox::held(&meta, ws, &ob_hook::running)) {
        return ExitCode::SUCCESS;
    }
    let waiting = ob_hook::inbox::Waiter {
        meta: &meta,
        ws,
        own,
        alive: &|| ob_hook::running(claude),
        now: &now_ms,
    };
    let Some(events) = ob_hook::inbox::wait(&waiting, &SystemPace) else {
        return ExitCode::SUCCESS;
    };
    drop(writeln!(std::io::stderr(), "{events}"));

    ExitCode::from(2)
}

/// `ob-hook permission-gate`: the `PermissionRequest` hook that routes a prompt to the @requests inbox.
fn permission_gate(env: &Env) -> ExitCode {
    let Ok(layers) = ob_config::load_root_layers(&env.root.join("config.yml")) else {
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

/// What the hook allows the daemon past the bound it asked for: the socket round trip and the read of the file.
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
    let background =
        || ob_hook::background_shells(std::process::id(), env.bg_scope == ob_hook::BgScope::Parent);

    file(&Ports {
        now: &now_ms,
        post: &post,
        notify_refresh: &notify,
        spawn_refresh: &spawn,
        background: &background,
        diagnostics: &diagnostics,
    })
}

/// The guard gives up this long after it starts (`GUARD_DEADLINE_MS`): the hook's own timeout is longer, and the agent would otherwise let the call run unchecked.
const GUARD_DEADLINE: Duration = Duration::from_secs(20);

/// `ob-hook guard [--record] [--agy]`: the `PreToolUse` guard.
fn guard(env: &Env, home: &std::path::Path, args: &[String]) -> ExitCode {
    let mut timer = Timer::start();
    let mut raw = Vec::new();

    timer.run("stdin", || drop(std::io::stdin().read_to_end(&mut raw)));

    let text = String::from_utf8_lossy(&raw).into_owned();
    let agent = env.agent;
    let tool = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|value| match agent {
            Agent::Claude => value
                .get("tool_name")
                .and_then(Value::as_str)
                .map(str::to_owned),
            Agent::Agy => from_agy(&value)
                .get("tool_name")
                .and_then(Value::as_str)
                .map(str::to_owned),
        });
    let record = args.iter().any(|arg| arg == "--record");
    let (sender, receiver) = mpsc::channel();
    let (worker_env, worker_home) = (env.clone(), home.to_path_buf());

    // the guard decides on a worker so the deadline can answer without it: when main returns, the worker ends with the process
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
        Err(RecvTimeoutError::Timeout) => ob_hook::guard::timed_out(tool.as_deref(), agent),
        Err(RecvTimeoutError::Disconnected) => ob_hook::guard::Outcome {
            code: 2,
            stdout: None,
            stderr: Some(
                "overbridge guard: internal error, blocking to be safe: the guard stopped without an answer"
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

/// The payload as the recorder reads it: Claude's must be a JSON object; agy's is translated to Claude's shape.
fn hook_input(raw: &[u8], agent: Agent) -> Option<Value> {
    let parsed: Value = serde_json::from_slice(raw).ok()?;

    match agent {
        Agent::Claude => parsed.is_object().then_some(parsed),
        Agent::Agy => Some(from_agy(&parsed)),
    }
}

/// `ob-hook [hook] [--agy]`: record one hook event. An event this binary does not know is dropped. agy reads a JSON answer from every hook, so it always gets one.
fn hook(env: &Env, home: &std::path::Path) -> ExitCode {
    let mut raw = Vec::new();

    drop(std::io::stdin().read_to_end(&mut raw));

    let reply = hook_input(&raw, env.agent)
        .filter(|input| route(input) == Route::Handle)
        .and_then(|input| {
            with_ports(env, home, |ports| {
                run(env, &input, ports, &mut Timer::start())
            })
        });

    match (reply, env.agent) {
        (Some(reply), _) => drop(writeln!(std::io::stdout(), "{}", reply.to_json())),
        (None, Agent::Agy) => drop(writeln!(std::io::stdout(), "{{}}")),
        (None, Agent::Claude) => {}
    }

    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let home = var("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let agent = if argv.iter().any(|arg| arg == "--agy") {
        Agent::Agy
    } else {
        Agent::Claude
    };
    let env = Env::from_vars(&var, &home).for_agent(agent);

    match argv.split_first().map(|(arg, rest)| (arg.as_str(), rest)) {
        Some(("agent-gate", rest)) => agent_gate(&env, rest),
        Some(("permission-gate", _)) => permission_gate(&env),
        Some(("inbox-wait", rest)) => inbox_wait(&env, rest),
        Some(("guard", rest)) => guard(&env, &home, rest),
        _ => hook(&env, &home),
    }
}
