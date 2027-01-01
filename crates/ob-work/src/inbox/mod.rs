//! The workspace inbox, in `ob_fs::inbox`'s file.
//!
//! `overbridge inbox ls [--unread] [--json] | wait [--timeout <seconds>] [--json] | read [--peek] [--json] |
//! push --category <c> --summary <text> [--body <text>] [--id <id>] | ack <id>... | ack --all`.

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use ob_cli::Env;
use ob_fs::inbox::{Event, Route, acknowledge, holds, read as read_events, update};
use ob_fs::{Pace, SystemPace};
use ob_inbox::Sender;
use ob_inbox::{Raise, kind_of, raise};
use serde_json::json;

use crate::{Exit, Io};

const WAIT_DEFAULT_S: u64 = 300;
/// Under the ten minutes a tool call may take.
const WAIT_MAX_S: u64 = 540;
const WAIT_POLL: Duration = Duration::from_millis(500);

const USAGE: &str = "usage: overbridge inbox ls [--unread] [--json] [--ws name]\n       overbridge inbox wait [--timeout <seconds, at most 540>] [--json] [--ws name]\n       overbridge inbox read [--peek] [--json] [--ws name]\n       overbridge inbox push --category <conflict|ci-failure|review-feedback|check-result|agent-done|next-stack|info> --summary <text> [--body <text>] [--id <id>] [--ws name]\n       overbridge inbox ack <id>... | --all [--ws name]";

/// The unread events, most urgent first, then oldest first.
fn unread(events: &[Event]) -> Vec<Event> {
    let mut found: Vec<Event> = events
        .iter()
        // a signed request is left for the hook, the only delivery that can vouch for it
        .filter(|event| event.read_at_ms.is_none() && !event.extra.contains_key("proof"))
        .cloned()
        .collect();

    by_urgency(&mut found);

    found
}

fn by_urgency(events: &mut [Event]) {
    events.sort_by_key(|event| (event.priority(), event.at_ms));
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

            let seen = match (event.read_at_ms, event.awaits_ack()) {
                (_, true) => format!(" (unacknowledged: {})", event.id),
                (Some(_), false) => " (read)".to_owned(),
                (None, false) => String::new(),
            };

            format!(
                "[{}]{seen} {}{body}{report}",
                event.category(),
                event.summary
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The parsed words, or none for anything Node's `parseArgs` would refuse.
#[derive(Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool mirrors one command switch"
)]
struct Flags {
    peek: bool,
    unread: bool,
    json: bool,
    defer_read: bool,
    all: bool,
    /// The words that are not options.
    ids: Vec<String>,
    timeout: Option<String>,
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
        let Some(named) = word.strip_prefix("--") else {
            flags.ids.push(word.to_owned());
            continue;
        };
        let (name, inline) = match named.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (named, None),
        };

        match name {
            "timeout" => flags.timeout = Some(value_of(inline, &mut rest)?),
            "category" => flags.category = Some(value_of(inline, &mut rest)?),
            "summary" => flags.summary = Some(value_of(inline, &mut rest)?),
            "body" => flags.body = Some(value_of(inline, &mut rest)?),
            "id" => flags.id = Some(value_of(inline, &mut rest)?),
            "ws" => flags.ws = Some(value_of(inline, &mut rest)?),
            _ if inline.is_none() => *switch(&mut flags, name)? = true,
            _ => return None,
        }
    }

    Some(flags)
}

fn switch<'flags>(flags: &'flags mut Flags, name: &str) -> Option<&'flags mut bool> {
    match name {
        "peek" => Some(&mut flags.peek),
        "unread" => Some(&mut flags.unread),
        "json" => Some(&mut flags.json),
        "defer-read" => Some(&mut flags.defer_read),
        "all" => Some(&mut flags.all),
        _ => None,
    }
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

    let (Some(flags), Some(sub @ ("ls" | "wait" | "read" | "push" | "ack"))) = (flags, sub) else {
        return refuse(io, USAGE);
    };
    // `ack` alone takes ids, or `--all` instead of them
    let named = !flags.ids.is_empty();
    let fits = if sub == "ack" {
        named != flags.all
    } else {
        !named && !flags.all
    };

    if !fits {
        return refuse(io, USAGE);
    }
    let Some(ws) = flags.ws.clone().or_else(|| env.name.clone()) else {
        return refuse(
            io,
            "overbridge: not inside a workspace. Either cd into one or pass --ws <name>",
        );
    };

    match crate::state::exists(&env.meta(), &ws) {
        Ok(true) => {}
        Ok(false) => return refuse(io, &format!("overbridge: no workspace '{ws}'")),
        Err(why) => return refuse(io, &format!("overbridge: {why}")),
    }
    match sub {
        "ls" => ls(&env.meta(), &ws, &flags, io),
        "wait" => wait(&env.meta(), &ws, &flags, &SystemPace, io),
        "read" => read(&env.meta(), &ws, &flags, io),
        "ack" => ack(&env.meta(), &ws, &flags, io),
        _ => push(&env.meta(), &ws, flags, io),
    }
}

/// Every event, or the unread ones, most urgent first. Marks nothing.
fn ls(meta: &Path, ws: &str, flags: &Flags, io: &mut Io<'_>) -> Exit {
    let mut events = read_events(meta, ws);

    if flags.unread {
        events = unread(&events);
    } else {
        by_urgency(&mut events);
    }
    let line = if flags.json {
        json!(events).to_string()
    } else if events.is_empty() {
        let kind = if flags.unread {
            "nothing unread"
        } else {
            "empty"
        };

        format!("inbox: {kind}")
    } else {
        render(&events)
    };

    drop(writeln!(io.out, "{line}"));

    Exit::Code(0)
}

/// Unread now, else the next events stored, including ones already marked read: the hook's waiter runs
/// mid-turn.
fn wait(meta: &Path, ws: &str, flags: &Flags, pace: &impl Pace, io: &mut Io<'_>) -> Exit {
    let limit = match flags.timeout.as_deref().map(str::parse::<u64>) {
        None => WAIT_DEFAULT_S,
        Some(Ok(seconds)) if seconds <= WAIT_MAX_S => seconds,
        Some(_) => return refuse(io, USAGE),
    };
    let start = pace.now();
    let at_start = read_events(meta, ws);
    let known: HashSet<&str> = at_start.iter().map(|event| event.id.as_str()).collect();
    let mut found = unread(&at_start);

    while found.is_empty()
        && pace
            .now()
            .duration_since(start)
            .is_ok_and(|waited| waited < Duration::from_secs(limit))
    {
        pace.pause(WAIT_POLL);
        found = read_events(meta, ws)
            .into_iter()
            .filter(|event| !known.contains(event.id.as_str()))
            .collect();
        by_urgency(&mut found);
    }
    let line = if flags.json {
        json!({ "timedOut": found.is_empty(), "events": found }).to_string()
    } else if found.is_empty() {
        format!("inbox: nothing new after {limit}s")
    } else {
        render(&found)
    };

    drop(writeln!(io.out, "{line}"));

    let ids: Vec<String> = found
        .into_iter()
        .filter(|event| event.read_at_ms.is_none())
        .map(|event| event.id)
        .collect();

    if ids.is_empty() {
        return Exit::Code(0);
    }
    if flags.defer_read {
        let receipt = json!({ "meta": meta, "ws": ws, "ids": ids });

        drop(writeln!(io.err, "{receipt}"));
    } else {
        let now = pace
            .now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|since| u64::try_from(since.as_millis()).ok())
            .unwrap_or_default();

        let _marked = update(meta, ws, pace, |all| {
            marked_read(all, &ids, Route::Wait, now)
        });
    }

    Exit::Code(0)
}

/// `events` with `ids` marked read at `now`.
fn marked_read(events: Vec<Event>, ids: &[String], route: Route, now: u64) -> Vec<Event> {
    events
        .into_iter()
        .map(|event| {
            if event.read_at_ms.is_none() && ids.contains(&event.id) {
                event.read_by(route, now)
            } else {
                event
            }
        })
        .collect()
}

fn read(meta: &Path, ws: &str, flags: &Flags, io: &mut Io<'_>) -> Exit {
    let events = unread(&read_events(meta, ws));

    if !flags.peek && !events.is_empty() {
        let now = io.now_ms;
        let ids: Vec<String> = events.iter().map(|event| event.id.clone()).collect();

        // a command the agent runs, so it arrives during that call
        let _marked = update(meta, ws, &SystemPace, |all| {
            marked_read(all, &ids, Route::ToolCall, now)
        });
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

fn ack(meta: &Path, ws: &str, flags: &Flags, io: &mut Io<'_>) -> Exit {
    let ids = (!flags.all).then_some(flags.ids.as_slice());
    let Some(done) = acknowledge(meta, ws, ids, &SystemPace) else {
        return refuse(io, "the inbox is locked. Try again");
    };
    let asked = ids.unwrap_or_default();
    let unknown: Vec<&str> = asked
        .iter()
        .filter(|id| !holds(meta, ws, id))
        .map(String::as_str)
        .collect();
    let unseen: Vec<String> = read_events(meta, ws)
        .into_iter()
        .filter(|event| event.awaits_ack() && asked.contains(&event.id))
        .map(|event| event.id)
        .collect();

    drop(writeln!(io.out, "inbox: acknowledged {}", done.len()));

    if !unknown.is_empty() {
        return refuse(
            io,
            &format!("overbridge: no such event: {}", unknown.join(" ")),
        );
    }
    if unseen.is_empty() {
        return Exit::Code(0);
    }

    refuse(
        io,
        &format!(
            "overbridge: not delivered yet, read them first with `overbridge inbox read`: {}",
            unseen.join(" ")
        ),
    )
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
    // a command agents and their scripts run; a person sends with `send`
    let event = event.from_sender(Sender::Agent.key());
    let priority = event.priority();
    let fresh = !holds(meta, ws, &event.id);
    let asked = kind_of(&category).map(|kind| Raise {
        source: event.id.clone(),
        kind,
        title: event.summary.clone(),
        automated: true,
    });

    let stored = update(meta, ws, &SystemPace, |mut all| {
        if all.iter().all(|known| known.id != event.id) {
            all.push(event);
        }

        all
    });

    if !stored {
        return refuse(io, "the inbox is locked. Try again");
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
