//! The agent's review-finding writers, `findings taxonomy|dispose|add|link`, as library code for the `findings_*` tools: they record what an
//! agent decided about the findings in `<meta>/findings/<workspace>.jsonl`, and the readers `ls` and `stats`. There is no CLI subcommand; the
//! MCP server calls [`run`]. `ingest` is not here, and `run` leaves it to the caller.

mod add;
mod args;
mod cluster;
mod collate;
mod dispose;
mod failure;
mod fields;
mod ids;
mod js;
mod list;
mod number;
mod reasons;
mod record;
mod render;
mod resolve;
mod stats;
mod store;
mod summary;

use std::path::Path;

use serde_json::Value;

use crate::failure::Failure;
use crate::record::Link;
use crate::store::Store;

const USAGE: &str = "usage: overbridge findings taxonomy
       overbridge findings ingest [<repo>] [--pr <n>] [--fresh]
       overbridge findings dispose --items '<{id,outcome,reason,note}|[...]>'
       overbridge findings add --items '<{source,reviewer,file,line,severity,summary,recommendation}|[...]>'
       overbridge findings link <id> <id>... [--key <name>]
       overbridge findings ls [--days <n>] [--source <s>] [--open] [--full] [--ws <name>] [--repo <name>] [--json]
       overbridge findings stats [--days <n>] [--ws <name>] [--repo <name>] [--json]";

/// Where the command runs.
#[derive(Debug, Clone, Copy)]
pub struct Env<'path> {
    /// The folder holding `findings/`.
    pub meta: &'path Path,
    /// The workspace the process is bound to.
    pub name: Option<&'path str>,
    /// The time now, in milliseconds since the epoch.
    pub now_ms: u64,
}

/// What the command printed and how it exited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// The exit code.
    pub code: i32,
    /// What it writes to stdout.
    pub stdout: String,
    /// What it writes to stderr.
    pub stderr: String,
}

impl Reply {
    fn line(text: &str) -> Self {
        Self {
            code: 0,
            stdout: format!("{text}\n"),
            stderr: String::new(),
        }
    }

    fn failed(failure: &Failure) -> Self {
        Self {
            code: 1,
            stdout: String::new(),
            stderr: format!("overbridge: {}\n", failure.0),
        }
    }
}

fn workspace<'path>(env: &Env<'path>) -> Result<&'path str, Failure> {
    env.name.ok_or_else(|| {
        Failure::from("findings runs in a workspace; --ws is for the read-only ls and stats")
    })
}

/// `--items` as a list of objects: one object or an array.
fn items(text: Option<&str>, example: &str) -> Result<Vec<Value>, Failure> {
    let Some(text) = text else {
        return Err(format!("--items is required, e.g. --items '{example}'").into());
    };

    match serde_json::from_str::<Value>(text) {
        Ok(Value::Array(list)) => Ok(list),
        Ok(other) => Ok(vec![other]),
        Err(err) => Err(format!(
            "--items is not valid JSON ({err}); got {}; expected e.g. {example}",
            js::utf16_prefix(text, 80)
        )
        .into()),
    }
}

fn link(
    ids: &[String],
    key: Option<&str>,
    env: &Env<'_>,
    store: &Store,
) -> Result<String, Failure> {
    let ws = workspace(env)?;

    if ids.len() < 2 {
        return Err(Failure::from(
            "link needs at least two finding ids: overbridge findings link <id> <id> [--key name]",
        ));
    }
    let known = store.known(ws);
    let missing: Vec<&str> = ids
        .iter()
        .map(String::as_str)
        .filter(|id| !known.contains(*id))
        .collect();

    if !missing.is_empty() {
        return Err(format!("no such finding in {ws}: {}", missing.join(", ")).into());
    }
    let first = ids.first().cloned().unwrap_or_default();

    store.append(
        ws,
        &[Link {
            kind: "finding-link",
            at: env.now_ms,
            ws: ws.to_owned(),
            ids: ids.to_vec(),
            key: key.map_or(first, str::to_owned),
        }],
    )?;

    Ok(format!("linked {} findings as one issue", ids.len()))
}

fn answer(sub: &str, rest: &[String], env: &Env<'_>) -> Result<Reply, Failure> {
    let words = args::parse(rest)?;
    let store = Store::new(env.meta);

    if sub == "taxonomy" {
        return Ok(Reply::line(&reasons::taxonomy()));
    }

    if matches!(sub, "ls" | "stats") {
        return list::run(sub, &words, &store, env.now_ms).map(|text| Reply::line(&text));
    }

    if sub == "link" {
        return link(&words.positionals, words.key.as_deref(), env, &store)
            .map(|text| Reply::line(&text));
    }

    if !words.positionals.is_empty() {
        return Err(Failure::from(USAGE));
    }
    let ws = workspace(env)?;
    let text = if sub == "dispose" {
        let list = items(words.items.as_deref(), dispose::EXAMPLE)?;

        dispose::dispose(&list, ws, env.now_ms, &store)?
    } else {
        let list = items(words.items.as_deref(), add::EXAMPLE)?;

        add::add(&list, ws, env.now_ms, &store)?
    };

    Ok(Reply::line(&text))
}

/// `argv` is `["findings", <sub>, <words>...]`. Answers `taxonomy`, `dispose`, `add`, `link`, `ls` and `stats`; any other word is none, left to the caller.
#[must_use]
pub fn run(argv: &[String], env: &Env<'_>) -> Option<Reply> {
    let [command, sub, rest @ ..] = argv else {
        return None;
    };

    if command != "findings"
        || !matches!(
            sub.as_str(),
            "taxonomy" | "dispose" | "add" | "link" | "ls" | "stats"
        )
    {
        return None;
    }

    Some(answer(sub, rest, env).unwrap_or_else(|failure| Reply::failed(&failure)))
}
