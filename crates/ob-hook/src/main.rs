//! `ob-hook`: the agent hook for the tool events, with the TypeScript hook as the fallback for the rest.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
fn exec_ts(env: &Env, stdin: &[u8]) -> ExitCode {
    let Some((program, args)) = env.ts_cli.split_first() else {
        return ExitCode::SUCCESS;
    };
    let fed = tempfile::tempfile().and_then(|mut f| {
        f.write_all(stdin)?;
        f.seek(SeekFrom::Start(0))?;

        Ok::<File, std::io::Error>(f)
    });
    let mut command = Command::new(program);

    command.args(args).arg("hook");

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

fn main() -> ExitCode {
    let home = var("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    let env = Env::from_vars(&var, &home);
    let mut raw = Vec::new();

    drop(std::io::stdin().read_to_end(&mut raw));

    let parsed: Option<Value> = serde_json::from_slice(&raw).ok().filter(Value::is_object);
    let killed = var(ob_hook::KILL_SWITCH).is_some_and(|v| !v.is_empty());

    let Some(input) = parsed.filter(|_| !killed) else {
        return exec_ts(&env, &raw);
    };

    if route(&input) == Route::Exec {
        return exec_ts(&env, &raw);
    }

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
    let spawn = |ws: &str| ob_hook::spawn_refresh(&env.self_cmd, ws, &home);
    let background = || ob_hook::background_shells(std::process::id(), env.bg_parent);

    let reply = run(
        &env,
        &input,
        &Ports {
            now: &now_ms,
            post: &post,
            notify_refresh: &notify,
            spawn_refresh: &spawn,
            background: &background,
        },
        &mut Timer::start(),
    );

    if let Some(reply) = reply {
        drop(writeln!(std::io::stdout(), "{}", reply.to_json()));
    }

    ExitCode::SUCCESS
}
