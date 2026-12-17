//! `overbridge app [<id> [start|stop|restart|status|log]] [--repo name] [--ws name] [--no-wait]`: the apps the repos of this workspace declare in
//! their `overbridge.yml`, started detached in a process group of their own.
//!
//! Everything that touches the machine goes through [`host::Host`], so the command's rules are tested with a fake. What this port does not
//! answer is left to TypeScript before it changes anything: a config it cannot load, an app that needs the branch (`when: feature-branch`),
//! a ready check that is not plain `http://` or `tcp`, an option it does not know.

use ob_cli::Env;
use ob_config::{load_config_file, load_root_layers};
use serde_json::Value;

use crate::{Exit, Io};

mod host;
mod spec;
#[cfg(test)]
mod tests;

pub(crate) use host::{Host, System, with_port};
use spec::{
    Found, Ready, Record, Spec, Status, apps_dir, describe, log_path, read_record, record_path,
    specs_of, status_of, write_record,
};

/// The workspace that holds the explore tab's apps too, besides every workspace in the state.
const EXPLORE_TAB: &str = "@explore";
const READY_TIMEOUT_MS: u64 = 60_000;
const POLL_MS: u64 = 250;
const STOP_GRACE_MS: u64 = 5_000;
const KILL_GRACE_MS: u64 = 2_000;
const STOP_POLL_MS: u64 = 50;

/// How a command stopped before it was done: the line TypeScript prints after `overbridge: `.
struct Fail(String);

type Done = Result<(), Fail>;

fn fail<T>(msg: impl Into<String>) -> Result<T, Fail> {
    Err(Fail(msg.into()))
}

/// The pool's first free port: one no workspace holds and nothing listens on.
fn allocate(
    env: &Env,
    host: &dyn Host,
    workspaces: &[String],
    repo: &str,
    spec: &Spec,
) -> Result<Option<u16>, Fail> {
    if spec.ports.is_empty() {
        return Ok(None);
    }
    let held: Vec<(String, Option<u16>)> = workspaces
        .iter()
        .map(String::as_str)
        .chain(std::iter::once(EXPLORE_TAB))
        .filter_map(|ws| {
            let rec = read_record(env, ws, repo, &spec.id)?;

            host.alive(rec.pid).then(|| (ws.to_owned(), rec.port))
        })
        .collect();

    if let Some(part) = spec
        .ports
        .iter()
        .find(|part| !held.iter().any(|(_, head)| *head == Some(**part)) && host.port_free(**part))
    {
        return Ok(Some(*part));
    }
    let who = if held.is_empty() {
        "in use by other processes".to_owned()
    } else {
        let list: Vec<String> = held
            .iter()
            .map(|(ws, part)| {
                format!(
                    "{ws}:{}",
                    part.map_or_else(|| "undefined".into(), |part| part.to_string())
                )
            })
            .collect();

        format!("held by {}", list.join(", "))
    };
    let ports: Vec<String> = spec.ports.iter().map(u16::to_string).collect();

    fail(format!(
        "no free port for {} ({}): {who}",
        spec.id,
        ports.join(", ")
    ))
}

fn kill_group(host: &dyn Host, pid: u32) {
    host.signal_group(pid, false);
    let mut waited = 0;

    while host.group_alive(pid) && waited < STOP_GRACE_MS {
        host.sleep_ms(STOP_POLL_MS);
        waited = waited.saturating_add(STOP_POLL_MS);
    }

    if host.group_alive(pid) {
        host.signal_group(pid, true);
        waited = 0;

        while host.group_alive(pid) && waited < KILL_GRACE_MS {
            host.sleep_ms(STOP_POLL_MS);
            waited = waited.saturating_add(STOP_POLL_MS);
        }
    }
}

/// Everything a start, stop or restart reads and writes.
struct Ctx<'a> {
    env: &'a Env,
    host: &'a dyn Host,
    workspaces: &'a [String],
    ws: &'a str,
    no_wait: bool,
}

fn start(ch: &Ctx<'_>, func: &Found, io: &mut Io<'_>) -> Done {
    let (env, host, ws, spec) = (ch.env, ch.host, ch.ws, &func.spec);

    if let Some(rec) = read_record(env, ws, &func.repo, &spec.id)
        && host.alive(rec.pid)
    {
        return fail(format!(
            "{} is already running in {ws} (pid {})",
            spec.id, rec.pid
        ));
    }
    let port = allocate(env, host, ch.workspaces, &func.repo, spec)?;

    std::fs::create_dir_all(apps_dir(env, ws, &func.repo))
        .or_else(|_| fail("cannot create the apps folder"))?;
    std::fs::remove_file(record_path(env, ws, &func.repo, &spec.id)).unwrap_or_default();
    let cwd = func.dir.join(&spec.dir);
    let log = log_path(env, ws, &func.repo, &spec.id);

    std::fs::write(&log, "").or_else(|_| fail("cannot write the app's log"))?;

    if let Some(prepare) = &spec.prepare {
        let code = host
            .run(&with_port(prepare, port), &cwd, Some(&log))
            .map(|(ch, _)| ch);

        if code != Some(0) {
            let code = code.map_or_else(|| "null".to_owned(), |ch| ch.to_string());

            return fail(format!(
                "{}: prepare failed (exit {code}); see {}",
                spec.id,
                log.display()
            ));
        }
    }
    let Some(pid) = host.spawn(&with_port(&spec.start, port), &cwd, &log) else {
        return fail(format!("{} could not start", spec.id));
    };
    let record = Record {
        pid,
        port,
        started_at_ms: host.now_ms(),
    };

    if !write_record(env, ws, &func.repo, &spec.id, &record) {
        return fail("cannot write the app's record");
    }
    let at = port.map_or_default(|part| format!(", port {part}"));

    note(
        io,
        &format!(
            "started {} (pid {pid}{at}); log: {}",
            spec.id,
            log.display()
        ),
    );

    let Some(ready) = spec.ready.as_ref().filter(|_| !ch.no_wait) else {
        return Ok(());
    };
    let mut waited = 0;

    while !host.ready(ready, port) {
        if !host.alive(pid) || waited >= READY_TIMEOUT_MS {
            return if status_of(env, host, ws, func) == Status::Exited {
                fail(format!(
                    "{} exited before it was ready; see {}",
                    spec.id,
                    log.display()
                ))
            } else {
                fail(format!(
                    "{} not ready after {}s",
                    spec.id,
                    READY_TIMEOUT_MS / 1000
                ))
            };
        }
        host.sleep_ms(POLL_MS);
        waited = waited.saturating_add(POLL_MS);
    }
    let url = match ready {
        Ready::Http(link) => Some(with_port(link, port)),
        Ready::Tcp(_) => port.map(|part| format!("http://localhost:{part}")),
    };

    note(
        io,
        &format!(
            "{} is ready{}",
            spec.id,
            url.as_ref().map_or_default(|link| format!(" at {link}"))
        ),
    );

    if spec.open
        && let Some(link) = url
    {
        host.open_browser(&link);
    }

    Ok(())
}

fn stop(ch: &Ctx<'_>, func: &Found, io: &mut Io<'_>) -> Done {
    let spec = &func.spec;
    let Some(record) = read_record(ch.env, ch.ws, &func.repo, &spec.id) else {
        note(io, &format!("{} is not running", spec.id));

        return Ok(());
    };

    if let Some(cmd) = &spec.stop {
        match ch.host.run(
            &with_port(cmd, record.port),
            &func.dir.join(&spec.dir),
            None,
        ) {
            Some((0, _)) => {}
            failed => {
                let (code, said) = failed.map_or_else(
                    || ("null".to_owned(), String::new()),
                    |(ch, item)| (ch.to_string(), item),
                );

                return fail(format!(
                    "{}: stop command failed (exit {code}): {said}",
                    spec.id
                ));
            }
        }
    }
    kill_group(ch.host, record.pid);
    std::fs::remove_file(record_path(ch.env, ch.ws, &func.repo, &spec.id)).unwrap_or_default();
    note(io, &format!("stopped {}", spec.id));

    Ok(())
}

fn note(io: &mut Io<'_>, line: &str) {
    // a closed stderr loses a progress line, never the command
    writeln!(io.err, "{line}").unwrap_or_default();
}

struct Args<'a> {
    ws: Option<&'a str>,
    repo: Option<&'a str>,
    no_wait: bool,
    words: Vec<&'a str>,
}

fn parse<'a>(args: &[&'a str]) -> Option<Args<'a>> {
    let mut first = Args {
        ws: None,
        repo: None,
        no_wait: false,
        words: Vec::new(),
    };
    let mut it = args.iter().copied();

    while let Some(world) = it.next() {
        match world {
            "--ws" => first.ws = Some(it.next()?),
            "--repo" => first.repo = Some(it.next()?),
            "--no-wait" => first.no_wait = true,
            flag if flag.starts_with('-') => return None,
            word => first.words.push(word),
        }
    }

    (first.words.len() <= 2).then_some(first)
}

/// Run `app` with `args` (the words after the command name).
pub(crate) fn run(env: &Env, host: &dyn Host, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(first) = parse(args) else {
        return Exit::Fallback;
    };
    let Some(ws) = first.ws.map(str::to_owned).or_else(|| env.name.clone()) else {
        return Exit::Fallback;
    };
    let Ok(text) = std::fs::read_to_string(env.meta().join("state.json")) else {
        return Exit::Fallback;
    };
    let Ok(state) = serde_json::from_str::<Value>(&text) else {
        return Exit::Fallback;
    };
    let Some(all) = state.get("workspaces").and_then(Value::as_object) else {
        return Exit::Fallback;
    };
    let Some(repos) = all
        .get(&ws)
        .and_then(|world| world.get("repos"))
        .and_then(Value::as_object)
    else {
        return Exit::Fallback;
    };
    let Some(found) = discover(
        env,
        &ws,
        repos
            .keys()
            .filter(|rec| first.repo.is_none_or(|obj| obj == rec.as_str())),
    ) else {
        return Exit::Fallback;
    };
    let workspaces: Vec<String> = all.keys().cloned().collect();
    let action = first.words.get(1).copied().unwrap_or("status");
    let outcome = dispatch(
        &Ctx {
            env,
            host,
            workspaces: &workspaces,
            ws: &ws,
            no_wait: first.no_wait,
        },
        &found,
        first.words.first().copied(),
        action,
        io,
    );

    match outcome {
        Ok(None) => Exit::Fallback,
        Ok(Some(())) => Exit::Code(0),
        Err(Fail(msg)) => {
            writeln!(io.err, "overbridge: {msg}").unwrap_or_default();
            Exit::Code(1)
        }
    }
}

fn discover<'a>(
    env: &Env,
    ws: &str,
    repos: impl Iterator<Item = &'a String>,
) -> Option<Vec<Found>> {
    let layers = load_root_layers(&env.root.join("config.yml")).ok()?;
    let mut out = Vec::new();

    for repo in repos {
        let dir = env.root.join(ws).join(repo);
        let owner = ob_cli::repos::owner_of(env, &layers, repo)?;
        let config = load_config_file(
            &dir.join("overbridge.yml"),
            Some(repo),
            &layers,
            owner.as_deref(),
        )
        .ok()?;

        out.extend(specs_of(&config)?.into_iter().map(|spec| Found {
            repo: repo.clone(),
            dir: dir.clone(),
            spec,
        }));
    }

    Some(out)
}

/// `Ok(None)` when nothing was done and TypeScript must answer.
fn dispatch(
    ch: &Ctx<'_>,
    found: &[Found],
    id: Option<&str>,
    action: &str,
    io: &mut Io<'_>,
) -> Result<Option<()>, Fail> {
    let Some(id) = id else {
        if found.is_empty() {
            note(
                io,
                &format!(
                    "no apps declared in {}; add an `apps:` list to a repo's overbridge.yml",
                    ch.ws
                ),
            );
        }

        for func in found {
            writeln!(io.out, "{}", describe(ch.env, ch.host, ch.ws, func)).unwrap_or_default();
        }

        return Ok(Some(()));
    };
    let matches: Vec<&Found> = found.iter().filter(|func| func.spec.id == id).collect();

    let [app] = matches.as_slice() else {
        // the message names the other apps or repos: TypeScript words it, and nothing has changed
        return Ok(None);
    };

    match action {
        "start" => start(ch, app, io)?,
        "stop" => stop(ch, app, io)?,
        "restart" => {
            stop(ch, app, io)?;
            start(ch, app, io)?;
        }
        "status" => {
            writeln!(io.out, "{}", describe(ch.env, ch.host, ch.ws, app)).unwrap_or_default();
        }
        "log" => writeln!(
            io.out,
            "{}",
            log_path(ch.env, ch.ws, &app.repo, &app.spec.id).display()
        )
        .unwrap_or_default(),
        _ => return Ok(None),
    }

    Ok(Some(()))
}
