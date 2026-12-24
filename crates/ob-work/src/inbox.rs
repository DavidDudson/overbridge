//! `overbridge inbox read [--peek] [--json] | push --category <c> --summary <text> [--body <text>] [--id <id>]`: the workspace inbox.
//!
//! The file is `ob_fs::inbox`'s.

use std::path::Path;

use ob_cli::Env;
use ob_fs::SystemPace;
use ob_fs::inbox::{Event, holds, read as read_events, update};
use ob_inbox::{Raise, kind_of, raise};
use serde_json::json;

use crate::phase::in_state;
use crate::{Exit, Io};

/// A read event stays in the file this long before a read prunes it.
const READ_KEPT_MS: u64 = 24 * 60 * 60 * 1000;

const USAGE: &str = "usage: overbridge inbox read [--peek] [--json] [--ws name]\n       overbridge inbox push --category <conflict|ci-failure|review-feedback|check-result|next-stack|info> --summary <text> [--body <text>] [--id <id>] [--ws name]";

/// The unread events, most urgent first, then oldest first.
fn unread(events: &[Event]) -> Vec<Event> {
    let mut found: Vec<Event> = events
        .iter()
        .filter(|event| event.read_at_ms.is_none())
        .cloned()
        .collect();

    found.sort_by_key(|event| (event.priority(), event.at_ms));

    found
}

fn render(events: &[Event]) -> String {
    events
        .iter()
        .map(|event| {
            let body = event.body.trim();
            let body = if body.is_empty() {
                String::new()
            } else {
                format!("\n{}", event.body.trim_end())
            };
            let report = event
                .report_path
                .as_deref()
                .filter(|path| !path.is_empty())
                .map_or_else(String::new, |path| format!("\nfull output: {path}"));

            format!("[{}] {}{body}{report}", event.category(), event.summary)
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The parsed words, or none for anything Node's `parseArgs` would refuse.
#[derive(Debug, Default)]
struct Flags {
    peek: bool,
    json: bool,
    category: Option<String>,
    summary: Option<String>,
    body: Option<String>,
    id: Option<String>,
    ws: Option<String>,
}

/// An option's value: the text after `=`, else the next word unless it looks like an option.
fn value_of<'words>(
    inline: Option<String>,
    rest: &mut impl Iterator<Item = &'words str>,
) -> Option<String> {
    inline.or_else(|| {
        rest.next()
            .filter(|next| !next.starts_with('-'))
            .map(str::to_owned)
    })
}

fn parse(words: &[&str]) -> Option<Flags> {
    let mut flags = Flags::default();
    let mut rest = words.iter().copied();

    while let Some(word) = rest.next() {
        let named = word.strip_prefix("--")?;
        let (name, inline) = match named.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (named, None),
        };

        match name {
            "peek" if inline.is_none() => flags.peek = true,
            "json" if inline.is_none() => flags.json = true,
            "category" => flags.category = Some(value_of(inline, &mut rest)?),
            "summary" => flags.summary = Some(value_of(inline, &mut rest)?),
            "body" => flags.body = Some(value_of(inline, &mut rest)?),
            "id" => flags.id = Some(value_of(inline, &mut rest)?),
            "ws" => flags.ws = Some(value_of(inline, &mut rest)?),
            _ => return None,
        }
    }

    Some(flags)
}

fn refuse(io: &mut Io<'_>, text: &str) -> Exit {
    drop(writeln!(io.err, "{text}"));

    Exit::Code(1)
}

/// `overbridge inbox`: `args` are the words after the command name.
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let (sub, rest) = args
        .split_first()
        .map_or((None, &[][..]), |(sub, rest)| (Some(*sub), rest));
    let flags = parse(rest);

    let (Some(flags), Some(sub @ ("read" | "push"))) = (flags, sub) else {
        return refuse(io, USAGE);
    };
    let Some(ws) = flags.ws.clone().or_else(|| env.name.clone()) else {
        return refuse(
            io,
            "overbridge: not inside a workspace; cd into one or pass --ws <name>",
        );
    };

    if !in_state(env, &ws) {
        return refuse(io, &format!("overbridge: no workspace '{ws}'"));
    }
    if sub == "read" {
        return read(&env.meta(), &ws, &flags, io);
    }

    push(&env.meta(), &ws, flags, io)
}

/// `events` with `ids` marked read at `now`, and the ones read a day ago or more dropped.
fn marked_read(events: Vec<Event>, ids: &[String], now: u64) -> Vec<Event> {
    events
        .into_iter()
        .map(|mut event| {
            if event.read_at_ms.is_none() && ids.contains(&event.id) {
                event.read_at_ms = Some(now);
            }

            event
        })
        .filter(|event| {
            event
                .read_at_ms
                .is_none_or(|at| now.saturating_sub(at) < READ_KEPT_MS)
        })
        .collect()
}

fn read(meta: &Path, ws: &str, flags: &Flags, io: &mut Io<'_>) -> Exit {
    let events = unread(&read_events(meta, ws));

    if !flags.peek && !events.is_empty() {
        let now = io.now_ms;
        let ids: Vec<String> = events.iter().map(|event| event.id.clone()).collect();

        let _marked = update(meta, ws, &SystemPace, |all| marked_read(all, &ids, now));
    }
    let line = if flags.json {
        json!(events).to_string()
    } else if events.is_empty() {
        "inbox: nothing unread".to_owned()
    } else {
        render(&events)
    };

    drop(writeln!(io.out, "{line}"));

    Exit::Code(0)
}

fn push(meta: &Path, ws: &str, flags: Flags, io: &mut Io<'_>) -> Exit {
    let (Some(category), Some(summary)) = (
        flags.category.filter(|text| !text.is_empty()),
        flags.summary.filter(|text| !text.is_empty()),
    ) else {
        return refuse(io, USAGE);
    };
    // messages arrive through `send` alone
    if category == "message" {
        return refuse(io, USAGE);
    }
    let id = flags
        .id
        .unwrap_or_else(|| format!("{category}:{}", io.now_ms));
    let body = flags.body.unwrap_or_default();
    let Some(event) = Event::new(id, &category, io.now_ms, summary, body) else {
        return refuse(io, USAGE);
    };
    let priority = event.priority();
    let fresh = !holds(meta, ws, &event.id);
    let asked = kind_of(&category).map(|kind| Raise {
        source: event.id.clone(),
        kind,
        title: event.summary.clone(),
    });

    let stored = update(meta, ws, &SystemPace, |mut all| {
        if all.iter().all(|known| known.id != event.id) {
            all.push(event);
        }

        all
    });

    if !stored {
        return refuse(io, "the inbox is locked; try again");
    }
    // after the event: a retry of a failed push gets a new id, and so would a second task
    if let Some(asked) = asked.filter(|_| fresh)
        && let Err(why) = raise(meta, ws, &[asked], &SystemPace)
    {
        drop(writeln!(io.err, "inbox: stored, but no task: {why}"));
    }
    drop(writeln!(
        io.out,
        "inbox: pushed {category} (priority {priority}) to {ws}"
    ));

    Exit::Code(0)
}
