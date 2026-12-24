//! `overbridge task add|dep|start|resolve|ls|status`: this workspace's task list, kept in its `state.json` record.

use std::path::Path;

use ob_cli::Env;
use ob_fs::{LockPolicy, SystemPace, UpdateError, update_json_then};
use ob_gh::iso_text;
use ob_history::store::file_for;
use ob_proto::Extra;
use ob_proto::gui::{TaskCounts, TaskStatus};
use ob_proto::history::{HistoryRecord, TasksRecord};
use ob_proto::state::{Task, TaskKind, TaskResult};
use ob_task::New;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::skill::{refuse, unknown_option};
use crate::{Exit, Io};

#[cfg(test)]
mod tests;

const USAGE: &str = "usage: overbridge task add <title> [--kind <kind>] [--after <ids>] | dep <id> <on> | \
                     start <id> | resolve <id> <resolution> [--note <text>] | ls [--json] | status [--json]";

enum Change {
    Add {
        title: String,
        kind: TaskKind,
        after: Vec<u64>,
    },
    Dep {
        id: u64,
        on: u64,
    },
    Start(u64),
    Resolve {
        id: u64,
        result: TaskResult,
        note: Option<String>,
    },
}

enum Ask {
    Change(Change),
    List { json: bool },
    Status { json: bool },
}

#[derive(Default)]
struct Args<'a> {
    kind: Option<&'a str>,
    after: Vec<&'a str>,
    note: Option<&'a str>,
    json: bool,
    words: Vec<&'a str>,
}

fn split<'a>(args: &[&'a str]) -> Result<Args<'a>, String> {
    let mut out = Args::default();
    let mut it = args.iter().copied();

    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .ok_or_else(|| format!("Option '{arg} <value>' argument missing"))
        };
        match arg {
            "--kind" => out.kind = Some(value()?),
            "--after" => out.after.push(value()?),
            "--note" => out.note = Some(value()?),
            "--json" => out.json = true,
            "--" => out.words.extend(it.by_ref()),
            flag if flag.starts_with('-') => return Err(unknown_option(flag)),
            word => out.words.push(word),
        }
    }

    Ok(out)
}

fn id(text: &str) -> Result<u64, String> {
    text.parse()
        .map_err(|_err| format!("'{text}' is not a task id"))
}

/// The value of an open enum, refusing one this build does not know.
fn known<T: DeserializeOwned>(text: &str, what: &str, choices: &[&str]) -> Result<T, String> {
    if !choices.contains(&text) {
        return Err(format!("{what} is one of {}", choices.join(", ")));
    }

    serde_json::from_value(json!(text)).map_err(|err| err.to_string())
}

const KINDS: [&str; 6] = ["impl", "commit", "ack", "ci", "conflict", "ac"];
const RESULTS: [&str; 5] = ["done", "obsolete", "skipped", "blocked", "failed"];

/// The first flag given that `verb` does not take.
fn stray(args: &Args<'_>, verb: &str) -> Option<&'static str> {
    [
        ("--kind", args.kind.is_some() && verb != "add"),
        ("--after", !args.after.is_empty() && verb != "add"),
        ("--note", args.note.is_some() && verb != "resolve"),
        ("--json", args.json && !matches!(verb, "ls" | "status")),
    ]
    .into_iter()
    .find_map(|(flag, stray)| stray.then_some(flag))
}

fn parse(args: &[&str]) -> Result<Ask, String> {
    let args = split(args)?;
    if let Some(&verb) = args.words.first()
        && let Some(flag) = stray(&args, verb)
    {
        return Err(format!("task {verb} takes no {flag}"));
    }
    let change = match args.words.as_slice() {
        ["ls"] => return Ok(Ask::List { json: args.json }),
        ["status"] => return Ok(Ask::Status { json: args.json }),
        ["add", title @ ..] if !title.is_empty() => Change::Add {
            title: title.join(" "),
            kind: known(args.kind.unwrap_or("impl"), "--kind", &KINDS)?,
            after: args
                .after
                .iter()
                .flat_map(|ids| ids.split(','))
                .map(id)
                .collect::<Result<_, _>>()?,
        },
        ["dep", task, on] => Change::Dep {
            id: id(task)?,
            on: id(on)?,
        },
        ["start", task] => Change::Start(id(task)?),
        ["resolve", task, result] => Change::Resolve {
            id: id(task)?,
            result: known(result, "the resolution", &RESULTS)?,
            note: args.note.map(str::to_owned),
        },
        _ => return Err(USAGE.to_owned()),
    };

    Ok(Ask::Change(change))
}

fn tasks_of(record: &Value) -> Result<Vec<Task>, String> {
    record.get("tasks").map_or_else(
        || Ok(Vec::new()),
        |tasks| {
            serde_json::from_value(tasks.clone()).map_err(|err| format!("state.json tasks: {err}"))
        },
    )
}

/// Apply `change` and answer what to print: the new id for `add`.
fn apply(
    tasks: &mut Vec<Task>,
    change: &Change,
    now: &str,
) -> Result<Option<u64>, ob_task::Refusal> {
    match change {
        Change::Add { title, kind, after } => {
            let new = New {
                title,
                kind: kind.clone(),
                after,
            };

            return ob_task::add(tasks, &new, now).map(Some);
        }
        Change::Dep { id, on } => ob_task::dep(tasks, *id, *on)?,
        Change::Start(id) => ob_task::start(tasks, *id, now)?,
        Change::Resolve { id, result, note } => {
            ob_task::resolve(tasks, *id, result.clone(), note.as_deref(), now)?;
        }
    }

    Ok(None)
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct Why(String);

/// Keep the new counts in the history of `ws`. The change is already made, so a failed append is dropped. A plain append:
/// cutting a full file here could drop a line another writer adds at the same time.
fn keep_counts(meta: &Path, ws: &str, counts: TaskCounts, at: u64) {
    let line = HistoryRecord::Tasks(Box::new(TasksRecord {
        at,
        counts,
        extra: Extra::new(),
    }));

    drop(ob_fs::append(
        &file_for(&meta.join("history"), ws),
        &[&line],
    ));
}

/// One locked read, change and write of the record of `ws`; a refusal writes nothing.
/// Counts that moved are recorded under the same lock, so history keeps the order of the changes.
fn update(meta: &Path, ws: &str, change: &Change, at: u64) -> Result<Option<u64>, String> {
    let now = iso_text(at);
    let done = update_json_then(
        &meta.join("state.json"),
        (&meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        || json!({"version": 1, "workspaces": {}}),
        (
            |state: &mut Value| {
                let record = state
                    .get_mut("workspaces")
                    .and_then(|all| all.get_mut(ws))
                    .and_then(Value::as_object_mut)
                    .ok_or_else(|| Why(format!("no workspace '{ws}'")))?;
                let mut tasks = tasks_of(&Value::Object(record.clone())).map_err(Why)?;
                let before = ob_task::counts(&ob_task::status(ws, &tasks));
                let id = apply(&mut tasks, change, &now).map_err(|why| Why(why.to_string()))?;
                let after = ob_task::counts(&ob_task::status(ws, &tasks));
                let tasks = serde_json::to_value(tasks).map_err(|err| Why(err.to_string()))?;
                record.insert("tasks".to_owned(), tasks);

                Ok::<_, Why>((id, (after != before).then_some(after)))
            },
            |(_, moved): &(Option<u64>, Option<TaskCounts>)| {
                if let Some(counts) = moved {
                    keep_counts(meta, ws, *counts, at);
                }
            },
        ),
    );

    done.map(|(id, _)| id).map_err(|err| match err {
        UpdateError::Aborted(Why(why)) => why,
        UpdateError::Fs(fault) => format!("state.json: {fault}"),
    })
}

fn read(meta: &Path, ws: &str) -> Result<Vec<Task>, String> {
    let text = std::fs::read_to_string(meta.join("state.json"))
        .map_err(|err| format!("state.json: {err}"))?;
    let state: Value = serde_json::from_str(&text).map_err(|err| format!("state.json: {err}"))?;
    let record = state
        .get("workspaces")
        .and_then(|all| all.get(ws))
        .ok_or_else(|| format!("no workspace '{ws}'"))?;

    tasks_of(record)
}

fn pretty(value: &impl serde::Serialize) -> Result<String, String> {
    serde_json::to_string_pretty(value)
        .map(|text| text + "\n")
        .map_err(|err| err.to_string())
}

fn list_text(tasks: &[Task]) -> String {
    let mut out = String::new();

    for task in tasks {
        let state = match (&task.resolution, &task.started_at) {
            (Some(done), _) => done.result.as_str(),
            (None, Some(_)) => "started",
            (None, None) => "open",
        };
        out.push_str(&[&task.id.to_string(), task.kind.as_str(), state, &task.title].join("\t"));
        out.push('\n');
    }

    out
}

fn status_text(status: &TaskStatus) -> String {
    format!(
        "left {}, blocked {}, ACs met {} skipped {} open {}\n",
        status.left.len(),
        status.blocked.len(),
        status.acs.met.len(),
        status.acs.skipped.len(),
        status.acs.open.len()
    )
}

fn answer(env: &Env, ws: &str, ask: &Ask, at: u64) -> Result<String, String> {
    let meta = env.meta();

    match ask {
        Ask::Change(change) => {
            Ok(update(&meta, ws, change, at)?.map_or_else(String::new, |id| format!("{id}\n")))
        }
        Ask::List { json } => {
            let tasks = read(&meta, ws)?;

            if *json {
                pretty(&tasks)
            } else {
                Ok(list_text(&tasks))
            }
        }
        Ask::Status { json } => {
            let status = ob_task::status(ws, &read(&meta, ws)?);

            if *json {
                pretty(&status)
            } else {
                Ok(status_text(&status))
            }
        }
    }
}

pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let ask = match parse(args) {
        Ok(ask) => ask,
        Err(why) => return refuse(io, &why),
    };
    let Some(ws) = env.name.as_deref() else {
        return refuse(io, "not inside a workspace; cd into one");
    };
    match answer(env, ws, &ask, io.now_ms) {
        Ok(text) => {
            drop(io.out.write_all(text.as_bytes()));

            Exit::Code(0)
        }
        Err(why) => refuse(io, &why),
    }
}
