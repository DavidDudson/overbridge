//! `overbridge app [<id> [start|stop|restart|status|log]] [--repo name] [--ws name] [--no-wait]`: apps declared in
//! this workspace's repos' `overbridge.yml`, started detached in their own process group.
//!
//! Machine access goes through [`Host`]. A failure is `overbridge: <message>`, exit 1.

use ob_argv::{Opt, parse};
use ob_cli::Env;
use ob_config::{load_config_file, load_root_layers};
use serde_json::Value;

use crate::ahead::default_branch;
use crate::git::{AheadGit as _, GitProc};
use crate::{Exit, Io};

#[cfg(test)]
mod tests;

use ob_apps::EXPLORE_TAB;
pub(crate) use ob_apps::System;
use ob_apps::{
    Found, Host, Ready, Record, Spec, Starter, Status, StopError, apps_dir, describe,
    kill_recorded, log_path, read_record, record_path, runs_under, specs_of, status_of, stop_app,
    with_port, write_record,
};

const READY_TIMEOUT_MS: u64 = 60_000;
const POLL_MS: u64 = 250;

/// How a command stopped before it was done: the line printed after `overbridge: `.
struct Fail(String);

type Done<T = ()> = Result<T, Fail>;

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
            let rec = read_record(&env.root, ws, repo, &spec.id)?;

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

/// Everything a start, stop or restart reads and writes.
struct Ctx<'a> {
    env: &'a Env,
    host: &'a dyn Host,
    workspaces: &'a [String],
    ws: &'a str,
    starter: Starter,
    no_wait: bool,
    /// Whether a `when: feature-branch` app may run now (any other app always may).
    available: &'a dyn Fn(&Found) -> Result<bool, Fail>,
}

fn start(ch: &Ctx<'_>, func: &Found, io: &mut Io<'_>) -> Done {
    let (env, host, ws, spec) = (ch.env, ch.host, ch.ws, &func.spec);

    if let Some(rec) = read_record(&env.root, ws, &func.repo, &spec.id)
        && host.alive(rec.pid)
    {
        return fail(format!(
            "{} is already running in {ws} (pid {})",
            spec.id, rec.pid
        ));
    }

    if spec.feature_branch && !(ch.available)(func)? {
        return fail(format!(
            "{} only runs on a feature branch; {} is on its default branch",
            spec.id, func.repo
        ));
    }
    let port = allocate(env, host, ch.workspaces, &func.repo, spec)?;

    std::fs::create_dir_all(apps_dir(&env.root, ws, &func.repo))
        .or_else(|_| fail("cannot create the apps folder"))?;
    std::fs::remove_file(record_path(&env.root, ws, &func.repo, &spec.id)).unwrap_or_default();
    let cwd = func.dir.join(&spec.dir);
    let log = log_path(&env.root, ws, &func.repo, &spec.id);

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
        by: Some(ch.starter),
        preferred: spec.ports.first().copied(),
    };

    if !write_record(&env.root, ws, &func.repo, &spec.id, &record) {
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
            return if status_of(&env.root, host, ws, func) == Status::Exited {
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
    match stop_app(ch.host, &ch.env.root, ch.ws, func) {
        Ok(true) => note(io, &format!("stopped {}", func.spec.id)),
        Ok(false) => note(io, &format!("{} is not running", func.spec.id)),
        Err(failed @ StopError::Command { .. }) => return fail(failed.to_string()),
    }

    Ok(())
}

fn note(io: &mut Io<'_>, line: &str) {
    // a closed stderr loses a progress line, never the command
    writeln!(io.err, "{line}").unwrap_or_default();
}

const USAGE: &str =
    "usage: overbridge app [<id> [start|stop|restart|status|log]] [--repo name] [--no-wait]";

const OPTIONS: [Opt; 3] = [
    Opt {
        name: "--ws",
        value: true,
    },
    Opt {
        name: "--repo",
        value: true,
    },
    Opt {
        name: "--no-wait",
        value: false,
    },
];

/// `state.json`: a file that is missing holds no workspaces.
fn read_state(env: &Env) -> Done<Value> {
    let odd = |what: &str| Fail(format!("state.json: {what}"));

    match std::fs::read_to_string(env.meta().join("state.json")) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .map_err(|err| odd(&format!("invalid JSON ({err})")))
            .and_then(|state| {
                if state.get("workspaces").is_some_and(Value::is_object) {
                    Ok(state)
                } else {
                    Err(odd("workspaces is not a mapping"))
                }
            }),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Ok(serde_json::json!({"version": 1, "workspaces": {}}))
        }
        Err(err) => Err(odd(&err.to_string())),
    }
}

/// The read-only checkouts of the default branch: `state.json` holds no record of them.
fn explore_world(env: &Env) -> Value {
    let repos: serde_json::Map<String, Value> = std::fs::read_dir(env.root.join(EXPLORE_TAB))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.'))
        .map(|repo| (repo, Value::Null))
        .collect();

    serde_json::json!({ "repos": repos })
}

/// Whether the repo's worktree is on a branch other than the repo's default: a detached HEAD or a missing worktree is not.
fn on_feature_branch(env: &Env, func: &Found) -> Result<bool, Fail> {
    let git = GitProc;
    let current = func
        .dir
        .exists()
        .then(|| git.out(&func.dir, &["branch", "--show-current"]))
        .flatten()
        .filter(|branch| !branch.is_empty());
    let Some(current) = current else {
        return Ok(false);
    };
    let Some(default) = default_branch(env, &git, &func.repo) else {
        return fail(format!(
            "unknown repo '{0}'. Register it with `overbridge repo add {0} <url>`",
            func.repo
        ));
    };

    Ok(current != default)
}

fn starter_of(local_action: Option<&str>, under_agent: impl FnOnce() -> bool) -> Starter {
    if local_action.is_none_or(str::is_empty) && under_agent() {
        Starter::Agent
    } else {
        Starter::User
    }
}

pub(crate) fn starter() -> Starter {
    starter_of(
        std::env::var(ob_action::LOCAL_VAR).ok().as_deref(),
        ob_proc::under_agent,
    )
}

/// Run `app` with `args` (the words after the command name).
pub(crate) fn run(
    env: &Env,
    host: &dyn Host,
    starter: Starter,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let words: Vec<String> = args.iter().map(|word| (*word).to_owned()).collect();

    match run_words(env, host, starter, &words, io) {
        Ok(()) => Exit::Code(0),
        Err(Fail(msg)) => {
            // a closed stderr cannot be reported anywhere
            writeln!(io.err, "overbridge: {msg}").unwrap_or_default();

            Exit::Code(1)
        }
    }
}

fn run_words(
    env: &Env,
    host: &dyn Host,
    starter: Starter,
    words: &[String],
    io: &mut Io<'_>,
) -> Done {
    let parsed = parse(words, &OPTIONS).or_else(|err| fail(err.to_string()))?;
    let ws = parsed
        .value("--ws")
        .map(str::to_owned)
        .or_else(|| env.name.clone())
        .filter(|name| !name.is_empty());
    let Some(ws) = ws else {
        return fail("not inside a workspace. Either cd into one or pass --ws <name>");
    };
    let state = read_state(env)?;
    let all = state
        .get("workspaces")
        .and_then(Value::as_object)
        .map_or_default(Clone::clone);
    let only = parsed.value("--repo").filter(|name| !name.is_empty());
    let explore = (ws == EXPLORE_TAB).then(|| explore_world(env));
    let Some(world) = all.get(&ws).or(explore.as_ref()) else {
        let stopped = match (parsed.positionals(), only) {
            ([id, action], Some(repo)) if action == "stop" => {
                stop_gone(env, host, [&ws, repo, id], io)
            }
            _ => false,
        };

        return if stopped {
            Ok(())
        } else {
            fail(format!("no workspace '{ws}'"))
        };
    };
    let repos: Vec<&String> = world
        .get("repos")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(serde_json::Map::keys)
        .filter(|rec| only.is_none_or(|obj| obj == rec.as_str()))
        .collect();
    let found = discover(env, &ws, &repos)?;
    let workspaces: Vec<String> = all.keys().cloned().collect();
    let available = |func: &Found| on_feature_branch(env, func);
    let ch = Ctx {
        env,
        host,
        workspaces: &workspaces,
        ws: &ws,
        starter,
        no_wait: parsed.flag("--no-wait"),
        available: &available,
    };

    dispatch(
        &ch,
        &found,
        parsed.positionals().first().map(String::as_str),
        parsed.positionals().get(1).map_or("status", String::as_str),
        io,
    )
}

fn stop_gone(env: &Env, host: &dyn Host, names: [&str; 3], io: &mut Io<'_>) -> bool {
    let [ws, repo, id] = names;
    let plain = |name: &str| !name.starts_with(['.', '@']) && !name.contains('/');
    let stopped = plain(ws)
        && plain(repo)
        && plain(id)
        && read_record(&env.root, ws, repo, id)
            .is_some_and(|record| runs_under(host, &env.root, ws, record.pid))
        && kill_recorded(host, &env.root, ws, repo, id);

    if stopped {
        note(io, &format!("stopped {id}"));
    }

    stopped
}

fn discover(env: &Env, ws: &str, repos: &[&String]) -> Result<Vec<Found>, Fail> {
    let layers = load_root_layers(&env.root.join("config.yml"), env.vocabulary)
        .or_else(|err| fail(err.refusal()))?;
    let mut out = Vec::new();

    for repo in repos {
        let dir = env.root.join(ws).join(repo);
        let Some(owner) = ob_cli::repos::owner_of(env, layers.to_json(), repo) else {
            return fail("repos.toml: cannot be read");
        };
        let config = load_config_file(
            &dir.join("overbridge.yml"),
            Some(repo),
            &layers,
            owner.as_deref(),
        )
        .or_else(|err| fail(err.refusal()))?;
        let Some(specs) = specs_of(&config) else {
            return fail(format!(
                "{repo}: overbridge.yml holds an app this command cannot read"
            ));
        };

        out.extend(specs.into_iter().map(|spec| Found {
            repo: (*repo).clone(),
            dir: dir.clone(),
            spec,
        }));
    }

    Ok(out)
}

/// The status line of an app: its words, and the hint when it cannot start on this branch.
fn line(ch: &Ctx<'_>, func: &Found) -> Result<String, Fail> {
    let text = describe(&ch.env.root, ch.host, ch.ws, func);

    if func.spec.feature_branch && !(ch.available)(func)? {
        Ok(format!("{text} (needs a feature branch)"))
    } else {
        Ok(text)
    }
}

fn dispatch(
    ch: &Ctx<'_>,
    found: &[Found],
    id: Option<&str>,
    action: &str,
    io: &mut Io<'_>,
) -> Done {
    let Some(id) = id.filter(|id| !id.is_empty()) else {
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
            writeln!(io.out, "{}", line(ch, func)?).unwrap_or_default();
        }

        return Ok(());
    };
    let matches: Vec<&Found> = found.iter().filter(|func| func.spec.id == id).collect();
    let app = match matches.as_slice() {
        [] => {
            let names: Vec<&str> = found.iter().map(|func| func.spec.id.as_str()).collect();
            let known = if names.is_empty() {
                String::new()
            } else {
                format!(" (apps: {})", names.join(", "))
            };

            return fail(format!("no app '{id}' in {}{known}", ch.ws));
        }
        [app] => *app,
        several => {
            let repos: Vec<&str> = several.iter().map(|func| func.repo.as_str()).collect();

            return fail(format!(
                "app '{id}' is declared in {}; pass --repo",
                repos.join(" and ")
            ));
        }
    };

    match action {
        "start" => start(ch, app, io),
        "stop" => stop(ch, app, io),
        "restart" => {
            stop(ch, app, io)?;
            start(ch, app, io)
        }
        "status" => {
            writeln!(io.out, "{}", line(ch, app)?).unwrap_or_default();

            Ok(())
        }
        "log" => {
            writeln!(
                io.out,
                "{}",
                log_path(&ch.env.root, ch.ws, &app.repo, &app.spec.id).display()
            )
            .unwrap_or_default();

            Ok(())
        }
        _ => fail(USAGE),
    }
}
