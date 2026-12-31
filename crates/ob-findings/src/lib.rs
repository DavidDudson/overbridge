//! The `findings_*` tools as library code (`taxonomy|dispose|triage|add|link|ls|stats` over `<meta>/findings/<workspace>.jsonl`); no CLI subcommand, the MCP server calls [`run`].
//!
//! `ingest` reads a PR through `pr context`, which only the caller can run: it gets the words from [`ingest_request`] and hands the output to [`ingest_record`].

mod add;
mod args;
pub mod asks;
mod cluster;
mod collate;
mod decisions;
mod dispose;
pub mod drafts;
mod failure;
pub mod feedback;
mod fields;
pub mod held;
pub mod human;
mod ids;
mod ingest;
mod js;
mod list;
mod number;
pub mod proof;
mod reasons;
mod record;
mod render;
mod resolve;
mod stats;
mod store;
mod summary;
mod triage;
mod undecided;

use std::path::Path;

use serde_json::Value;

pub use crate::decisions::{decided, decisions_file, newest_decisions, safe_name};
pub use crate::dispose::{NoteFault, fix_note};
use crate::failure::Failure;
use crate::record::Link;
use crate::store::Store;
pub use crate::undecided::{Undecided, refusal, undecided, undecided_anywhere};

const USAGE: &str = "usage: overbridge findings taxonomy
       overbridge findings ingest [<repo>] [--pr <n>] [--fresh]
       overbridge findings dispose --items '<{id,outcome,reason,note}|[...]>'
       overbridge findings add --items '<{source,reviewer,file,line,severity,summary,recommendation,bug,proof}|[...]>'
       overbridge findings triage --items '<{id,category,recommend}|[...]>'
       overbridge findings link <id> <id>... [--key <name>]
       overbridge findings ls [--days <n>] [--source <s>] [--open] [--full] [--ws <name>] [--repo <name>] [--json]
       overbridge findings stats [--days <n>] [--ws <name>] [--repo <name>] [--json]";

#[derive(Debug, Clone, Copy)]
pub struct Env<'path> {
    /// The folder holding `findings/`.
    pub meta: &'path Path,
    /// The workspace the process is bound to.
    pub name: Option<&'path str>,
    /// Milliseconds since the epoch.
    pub now_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub code: i32,
    pub stdout: String,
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

fn ingest_workspace<'path>(env: &Env<'path>) -> Result<&'path str, Failure> {
    env.name
        .ok_or_else(|| Failure::from("findings runs in a workspace"))
}

fn workspace<'path>(env: &Env<'path>) -> Result<&'path str, Failure> {
    env.name.ok_or_else(|| {
        Failure::from("findings runs in a workspace; --ws is for the read-only ls and stats")
    })
}

/// One object or an array.
fn items(text: Option<&str>, example: &str) -> Result<Vec<Value>, Failure> {
    let Some(text) = text else {
        return Err(format!("--items is required, e.g. --items '{example}'").into());
    };

    match serde_json::from_str::<Value>(text) {
        Ok(Value::Array(list)) => Ok(list),
        Ok(other) => Ok(vec![other]),
        Err(err) => Err(format!(
            "--items is not valid JSON ({err}). Got {}. Expected e.g. {example}",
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

        dispose::dispose(&list, ws, env.now_ms, "agent", &store)?
    } else if sub == "triage" {
        let list = items(words.items.as_deref(), triage::EXAMPLE)?;

        triage::triage(&list, ws, env.now_ms, &store)?
    } else {
        let list = items(words.items.as_deref(), add::EXAMPLE)?;

        add::add(&list, ws, env.now_ms, &store)?
    };

    Ok(Reply::line(&text))
}

#[derive(Debug, Clone, Copy)]
pub struct Context<'out> {
    pub code: i32,
    pub stdout: &'out str,
    pub stderr: &'out str,
}

/// `argv` is `["findings", "ingest", <words>...]`. A usage error, an option the command does not take or no workspace ends the call
/// with its reply instead. None for any other command.
#[must_use]
pub fn ingest_request(argv: &[String], env: &Env<'_>) -> Option<Result<Vec<String>, Reply>> {
    let [command, sub, rest @ ..] = argv else {
        return None;
    };

    if command != "findings" || sub != "ingest" {
        return None;
    }
    let asked = args::parse_with(rest, &["pr"], &["fresh"])
        .and_then(|words| ingest::request(&words))
        .and_then(|words| ingest_workspace(env).map(|_| words));

    Some(asked.map_err(|failure| Reply::failed(&failure)))
}

#[must_use]
pub fn ingest_record(context: &Context<'_>, env: &Env<'_>) -> Reply {
    if context.code != 0 {
        let said = context.stderr.trim();
        let said = if said.is_empty() {
            format!("no PR context: pr context exited {}", context.code)
        } else {
            said.to_owned()
        };

        return Reply {
            code: 1,
            stdout: String::new(),
            stderr: if said.starts_with("overbridge: ") {
                format!("{said}\n")
            } else {
                format!("overbridge: {said}\n")
            },
        };
    }
    let answered = ingest_workspace(env)
        .and_then(|ws| ingest::record(context.stdout, ws, env.now_ms, &Store::new(env.meta)));

    answered.map_or_else(|failure| Reply::failed(&failure), |text| Reply::line(&text))
}

/// `argv` is `["findings", <sub>, <words>...]`. Answers `taxonomy`, `dispose`, `triage`, `add`, `link`, `ls` and `stats`; any other word is none.
#[must_use]
pub fn run(argv: &[String], env: &Env<'_>) -> Option<Reply> {
    let [command, sub, rest @ ..] = argv else {
        return None;
    };

    if command != "findings"
        || !matches!(
            sub.as_str(),
            "taxonomy" | "dispose" | "triage" | "add" | "link" | "ls" | "stats"
        )
    {
        return None;
    }

    Some(answer(sub, rest, env).unwrap_or_else(|failure| Reply::failed(&failure)))
}
