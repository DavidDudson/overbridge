//! `ob-hook`: the agent hook for the tool events, with the TypeScript hook as the fallback for the rest.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_fs::{Pace, SystemPace};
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
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// Say why the TypeScript hook did not run, on stderr: the agent shows it as a hook error instead of losing the event unseen.
fn report(program: &str, why: &std::io::Error) -> ExitCode {
    drop(writeln!(
        std::io::stderr(),
        "ob-hook: cannot run the TypeScript hook `{program}`: {why}"
    ));

    ExitCode::FAILURE
}

/// Run the TypeScript hook on `stdin`, replacing this process. When no temp file can hold the payload it is piped to a child
/// instead, so the event reaches TypeScript either way.
fn exec_ts(env: &Env, stdin: &[u8], subcommand: &[String]) -> ExitCode {
    let Some((program, args)) = env.ts_cli.split_first() else {
        return ExitCode::SUCCESS;
    };
    let fed = tempfile::tempfile().and_then(|mut f| {
        f.write_all(stdin)?;
        f.seek(SeekFrom::Start(0))?;

        Ok::<File, std::io::Error>(f)
    });
    let mut command = Command::new(program);

    command.args(args).args(subcommand);

    if let Ok(file) = fed {
        return report(program, &command.stdin(file).exec());
    }

    command.stdin(Stdio::piped());

    let child = command.spawn().and_then(|mut child| {
        if let Some(mut pipe) = child.stdin.take() {
            pipe.write_all(stdin)?;
        }

        child.wait()
    });

    match child {
        Ok(status) => status
            .code()
            .and_then(|c| u8::try_from(c).ok())
            .map_or(ExitCode::FAILURE, ExitCode::from),
        Err(why) => report(program, &why),
    }
}

/// `ob-hook agent-gate [--wait-seconds <n>]`: the subagent gate.
fn agent_gate(env: &Env, args: &[String]) -> ExitCode {
    let mut timer = Timer::start();
    let mut raw = Vec::new();

    timer.run("stdin", || drop(std::io::stdin().read_to_end(&mut raw)));

    if var(ob_hook::KILL_SWITCH).is_some_and(|v| !v.is_empty()) {
        let sub: Vec<String> = std::iter::once("agent-gate".to_owned())
            .chain(args.iter().cloned())
            .collect();

        return exec_ts(env, &raw, &sub);
    }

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

/// Run `f` with the real ports: the clock, the server client and the refresh spawner.
fn with_ports<R>(env: &Env, home: &std::path::Path, f: impl FnOnce(&Ports<'_>) -> R) -> R {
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
    let notify = |ws: &str| client.notify_refresh(ws, &NotifyOptions::default());
    let spawn = |ws: &str| ob_hook::spawn_refresh(&env.self_cmd, ws, home);
    let background = || ob_hook::background_shells(std::process::id(), env.bg_parent);

    f(&Ports {
        now: &now_ms,
        post: &post,
        notify_refresh: &notify,
        spawn_refresh: &spawn,
        background: &background,
    })
}

/// The guard gives up this long after it starts (`GUARD_DEADLINE_MS`): the hook's own timeout is longer, and Claude would otherwise let the call run unchecked.
const GUARD_DEADLINE: Duration = Duration::from_secs(20);

/// `ob-hook guard [--record] [--agy]`: the `PreToolUse` guard. agy's rules and the kill switch run the TypeScript guard.
fn guard(env: &Env, home: &std::path::Path, args: &[String]) -> ExitCode {
    let mut timer = Timer::start();
    let mut raw = Vec::new();

    timer.run("stdin", || drop(std::io::stdin().read_to_end(&mut raw)));

    let killed = var(ob_hook::KILL_SWITCH).is_some_and(|v| !v.is_empty());

    if killed || args.iter().any(|a| a == "--agy") {
        let sub: Vec<String> = std::iter::once("guard".to_owned())
            .chain(args.iter().cloned())
            .collect();

        return exec_ts(env, &raw, &sub);
    }

    let text = String::from_utf8_lossy(&raw).into_owned();
    let tool = serde_json::from_str::<Value>(&text).ok().and_then(|v| {
        v.get("tool_name")
            .and_then(Value::as_str)
            .map(str::to_owned)
    });
    let answered = Arc::new(AtomicBool::new(false));
    let watchdog = Arc::clone(&answered);

    std::thread::spawn(move || {
        SystemPace.pause(GUARD_DEADLINE);

        if !watchdog.swap(true, Ordering::SeqCst) {
            let outcome = ob_hook::guard::timed_out(tool.as_deref());

            emit(&outcome);
            #[allow(
                clippy::exit,
                reason = "the deadline answered; the guard thread is still deciding and must not answer twice"
            )]
            std::process::exit(i32::from(outcome.code));
        }
    });

    let record = args.iter().any(|a| a == "--record");
    let outcome = with_ports(env, home, |ports| {
        ob_hook::guard::run_guard(env, &text, record, &var, "", ports, &mut timer)
    });

    if answered.swap(true, Ordering::SeqCst) {
        return ExitCode::from(2);
    }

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

fn main() -> ExitCode {
    let home = var("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    let env = Env::from_vars(&var, &home);
    let argv: Vec<String> = std::env::args().skip(1).collect();

    if let Some(("agent-gate", rest)) = argv.split_first().map(|(a, rest)| (a.as_str(), rest)) {
        return agent_gate(&env, rest);
    }

    if let Some(("guard", rest)) = argv.split_first().map(|(a, rest)| (a.as_str(), rest)) {
        return guard(&env, &home, rest);
    }

    let hook_args = ["hook".to_owned()];
    let mut raw = Vec::new();

    drop(std::io::stdin().read_to_end(&mut raw));

    let parsed: Option<Value> = serde_json::from_slice(&raw).ok().filter(Value::is_object);
    let killed = var(ob_hook::KILL_SWITCH).is_some_and(|v| !v.is_empty());

    let Some(input) = parsed.filter(|_| !killed) else {
        return exec_ts(&env, &raw, &hook_args);
    };

    if route(&input) == Route::Exec {
        return exec_ts(&env, &raw, &hook_args);
    }

    let reply = with_ports(&env, &home, |ports| {
        run(&env, &input, ports, &mut Timer::start())
    });

    if let Some(reply) = reply {
        drop(writeln!(std::io::stdout(), "{}", reply.to_json()));
    }

    ExitCode::SUCCESS
}
