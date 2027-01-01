//! `overbridge task add|dep|start|triage|resolve|ls|status`: this workspace's task list, kept in its `state.json` record.

use std::path::Path;

use ob_cli::Env;
use ob_fs::SystemPace;
use ob_inbox::{change_tasks, tasks_of};
use ob_proto::gui::TaskStatus;
use ob_proto::state::{CommentOutcome, Task, TaskKind, TaskResult};
use ob_proto::state_view::Workspaces;
use ob_task::{New, Verdict};
use ob_time::iso_text;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::skill::{refuse, unknown_option};
use crate::{Exit, Io};

#[cfg(test)]
mod tests;

const USAGE: &str = "usage: overbridge task add <title> [--kind <kind>] [--after <ids>] | dep <id> <on> | \
                     start <id> | \
                     triage <id> <comment> fix [--title <text>] | triage <id> <comment> decline --note <reason> | \
                     resolve <id> <resolution> [--note <text>] [--commit <sha>] | ls [--json] | status [--json]";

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
        commit: Option<String>,
    },
    Triage {
        id: u64,
        comment: String,
        /// `Ok` opens a fix task with that title, `Err` declines for that reason.
        verdict: Result<Option<String>, String>,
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
    commit: Option<&'a str>,
    title: Option<&'a str>,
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
            "--commit" => out.commit = Some(value()?),
            "--title" => out.title = Some(value()?),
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
        (
            "--note",
            args.note.is_some() && !matches!(verb, "resolve" | "triage"),
        ),
        ("--commit", args.commit.is_some() && verb != "resolve"),
        ("--title", args.title.is_some() && verb != "triage"),
        ("--json", args.json && !matches!(verb, "ls" | "status")),
    ]
    .into_iter()
    .find_map(|(flag, stray)| stray.then_some(flag))
}

fn verdict_of(
    word: &str,
    title: Option<&str>,
    note: Option<&str>,
) -> Result<Result<Option<String>, String>, String> {
    match (word, title, note) {
        ("fix", title, None) => Ok(Ok(title.map(str::to_owned))),
        ("decline", None, note) => Ok(Err(note.unwrap_or_default().to_owned())),
        ("fix", ..) => Err("task triage fix takes no --note".to_owned()),
        ("decline", ..) => Err("task triage decline takes no --title".to_owned()),
        _ => Err("the verdict is one of fix, decline".to_owned()),
    }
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
            commit: args.commit.map(str::to_owned),
        },
        ["triage", task, comment, verdict] => Change::Triage {
            id: id(task)?,
            comment: (*comment).to_owned(),
            verdict: verdict_of(verdict, args.title, args.note)?,
        },
        _ => return Err(USAGE.to_owned()),
    };

    Ok(Ask::Change(change))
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
        Change::Resolve {
            id,
            result,
            note,
            commit,
        } => {
            let said = (note.as_deref(), commit.as_deref());
            ob_task::resolve(tasks, *id, result.clone(), said, now)?;
        }
        Change::Triage {
            id,
            comment,
            verdict,
        } => {
            let verdict = match verdict {
                Ok(title) => Verdict::Fix(title.as_deref()),
                Err(reason) => Verdict::Decline(reason),
            };

            return ob_task::triage(tasks, *id, comment, verdict, now);
        }
    }

    Ok(None)
}

/// One locked read, change and write of the record of `ws`; a refusal writes nothing.
fn update(meta: &Path, ws: &str, change: &Change, at: u64) -> Result<Option<u64>, String> {
    let now = iso_text(at);

    change_tasks(meta, ws, &SystemPace, at, |tasks| {
        apply(tasks, change, &now).map_err(|why| why.to_string())
    })
    .map_err(|why| why.to_string())
}

fn read(meta: &Path, ws: &str) -> Result<Vec<Task>, String> {
    let none = || format!("no workspace '{ws}'");
    let state = crate::state::load(meta)
        .map_err(|why| why.to_string())?
        .ok_or_else(none)?;
    let record = Workspaces::of(&state)
        .and_then(|all| all.record(ws))
        .map_err(|why| why.to_string())?
        .ok_or_else(none)?;

    tasks_of(&Value::Object(record.fields().clone())).map_err(|why| why.to_string())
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
        for comment in &task.comments {
            let outcome = match &comment.outcome {
                None => "untriaged".to_owned(),
                Some(CommentOutcome::Fix { task }) => format!("fix in task {task}"),
                Some(CommentOutcome::Met { commit, .. }) => format!("met in {commit}"),
                Some(CommentOutcome::Declined { reason }) => format!("declined: {reason}"),
            };
            out.push_str(&["", &comment.id, &outcome, &comment.label].join("\t"));
            out.push('\n');
        }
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
        return refuse(io, "not inside a workspace. Change into one first");
    };
    match answer(env, ws, &ask, io.now_ms) {
        Ok(text) => {
            drop(io.out.write_all(text.as_bytes()));

            Exit::Code(0)
        }
        Err(why) => refuse(io, &why),
    }
}
