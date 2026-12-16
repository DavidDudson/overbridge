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
            let r = read_record(env, ws, repo, &spec.id)?;

            host.alive(r.pid).then(|| (ws.to_owned(), r.port))
        })
        .collect();

    if let Some(p) = spec
        .ports
        .iter()
        .find(|p| !held.iter().any(|(_, h)| *h == Some(**p)) && host.port_free(**p))
    {
        return Ok(Some(*p));
    }
    let who = if held.is_empty() {
        "in use by other processes".to_owned()
    } else {
        let list: Vec<String> = held
            .iter()
            .map(|(ws, p)| {
                format!(
                    "{ws}:{}",
                    p.map_or_else(|| "undefined".into(), |p| p.to_string())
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
        waited += STOP_POLL_MS;
    }

    if host.group_alive(pid) {
        host.signal_group(pid, true);
        waited = 0;

        while host.group_alive(pid) && waited < KILL_GRACE_MS {
            host.sleep_ms(STOP_POLL_MS);
            waited += STOP_POLL_MS;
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

fn start(c: &Ctx<'_>, f: &Found, io: &mut Io<'_>) -> Done {
    let (env, host, ws, spec) = (c.env, c.host, c.ws, &f.spec);

    if let Some(r) = read_record(env, ws, &f.repo, &spec.id)
        && host.alive(r.pid)
    {
        return fail(format!(
            "{} is already running in {ws} (pid {})",
            spec.id, r.pid
        ));
    }
    let port = allocate(env, host, c.workspaces, &f.repo, spec)?;

    std::fs::create_dir_all(apps_dir(env, ws, &f.repo))
        .or_else(|_| fail("cannot create the apps folder"))?;
    std::fs::remove_file(record_path(env, ws, &f.repo, &spec.id)).unwrap_or_default();
    let cwd = f.dir.join(&spec.dir);
    let log = log_path(env, ws, &f.repo, &spec.id);

    std::fs::write(&log, "").or_else(|_| fail("cannot write the app's log"))?;

    if let Some(prepare) = &spec.prepare {
        let code = host
            .run(&with_port(prepare, port), &cwd, Some(&log))
            .map(|(c, _)| c);

        if code != Some(0) {
            let code = code.map_or_else(|| "null".to_owned(), |c| c.to_string());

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

    if !write_record(env, ws, &f.repo, &spec.id, &record) {
        return fail("cannot write the app's record");
    }
    let at = port.map_or_default(|p| format!(", port {p}"));

    note(
        io,
        &format!(
            "started {} (pid {pid}{at}); log: {}",
            spec.id,
            log.display()
        ),
    );

    let Some(ready) = spec.ready.as_ref().filter(|_| !c.no_wait) else {
        return Ok(());
    };
    let mut waited = 0;

    while !host.ready(ready, port) {
        if !host.alive(pid) || waited >= READY_TIMEOUT_MS {
            return if status_of(env, host, ws, f) == Status::Exited {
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
        waited += POLL_MS;
    }
    let url = match ready {
        Ready::Http(u) => Some(with_port(u, port)),
        Ready::Tcp(_) => port.map(|p| format!("http://localhost:{p}")),
    };

    note(
        io,
        &format!(
            "{} is ready{}",
            spec.id,
            url.as_ref().map_or_default(|u| format!(" at {u}"))
        ),
    );

    if spec.open
        && let Some(u) = url
    {
        host.open_browser(&u);
    }

    Ok(())
}

fn stop(c: &Ctx<'_>, f: &Found, io: &mut Io<'_>) -> Done {
    let spec = &f.spec;
    let Some(record) = read_record(c.env, c.ws, &f.repo, &spec.id) else {
        note(io, &format!("{} is not running", spec.id));

        return Ok(());
    };

    if let Some(cmd) = &spec.stop {
        match c
            .host
            .run(&with_port(cmd, record.port), &f.dir.join(&spec.dir), None)
        {
            Some((0, _)) => {}
            failed => {
                let (code, said) = failed.map_or_else(
                    || ("null".to_owned(), String::new()),
                    |(c, s)| (c.to_string(), s),
                );

                return fail(format!(
                    "{}: stop command failed (exit {code}): {said}",
                    spec.id
                ));
            }
        }
    }
    kill_group(c.host, record.pid);
    std::fs::remove_file(record_path(c.env, c.ws, &f.repo, &spec.id)).unwrap_or_default();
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
    let mut a = Args {
        ws: None,
        repo: None,
        no_wait: false,
        words: Vec::new(),
    };
    let mut it = args.iter().copied();

    while let Some(w) = it.next() {
        match w {
            "--ws" => a.ws = Some(it.next()?),
            "--repo" => a.repo = Some(it.next()?),
            "--no-wait" => a.no_wait = true,
            flag if flag.starts_with('-') => return None,
            word => a.words.push(word),
        }
    }

    (a.words.len() <= 2).then_some(a)
}

/// Run `app` with `args` (the words after the command name).
pub(crate) fn run(env: &Env, host: &dyn Host, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(a) = parse(args) else {
        return Exit::Fallback;
    };
    let Some(ws) = a.ws.map(str::to_owned).or_else(|| env.name.clone()) else {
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
        .and_then(|w| w.get("repos"))
        .and_then(Value::as_object)
    else {
        return Exit::Fallback;
    };
    let Some(found) = discover(
        env,
        &ws,
        repos
            .keys()
            .filter(|r| a.repo.is_none_or(|o| o == r.as_str())),
    ) else {
        return Exit::Fallback;
    };
    let workspaces: Vec<String> = all.keys().cloned().collect();
    let action = a.words.get(1).copied().unwrap_or("status");
    let outcome = dispatch(
        &Ctx {
            env,
            host,
            workspaces: &workspaces,
            ws: &ws,
            no_wait: a.no_wait,
        },
        &found,
        a.words.first().copied(),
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
    c: &Ctx<'_>,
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
                    c.ws
                ),
            );
        }

        for f in found {
            writeln!(io.out, "{}", describe(c.env, c.host, c.ws, f)).unwrap_or_default();
        }

        return Ok(Some(()));
    };
    let matches: Vec<&Found> = found.iter().filter(|f| f.spec.id == id).collect();

    let [app] = matches.as_slice() else {
        // the message names the other apps or repos: TypeScript words it, and nothing has changed
        return Ok(None);
    };

    match action {
        "start" => start(c, app, io)?,
        "stop" => stop(c, app, io)?,
        "restart" => {
            stop(c, app, io)?;
            start(c, app, io)?;
        }
        "status" => writeln!(io.out, "{}", describe(c.env, c.host, c.ws, app)).unwrap_or_default(),
        "log" => writeln!(
            io.out,
            "{}",
            log_path(c.env, c.ws, &app.repo, &app.spec.id).display()
        )
        .unwrap_or_default(),
        _ => return Ok(None),
    }

    Ok(Some(()))
}
