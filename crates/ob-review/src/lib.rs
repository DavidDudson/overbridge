//! Review handling: `overbridge review` and `local-review clear`, over the panel's reviewer outputs and the
//! feedback held for the user.
//!
//! A refusal is `overbridge: <message>` on stderr and exit 1; a command line that fits no subcommand prints the usage.

mod aggregate;
mod aggregate_out;
mod aggregate_run;
#[cfg(test)]
mod aggregate_tests;
mod ask;
mod context;
mod draft;
pub mod facts;
#[cfg(test)]
mod glob_tests;
mod hold;
#[cfg(test)]
mod hold_tests;
mod infer;
mod infer_run;
#[cfg(test)]
mod infer_tests;
mod local_review;
pub use local_review::clear as clear_local;
mod locale;
mod mark;
#[cfg(test)]
mod mark_tests;
mod outcome;
#[cfg(test)]
mod outcome_tests;
mod panel;
mod persona;
pub use persona::is_persona_name;
mod plan;
pub use plan::{Disabled, Named, ReadIssue, Reads};
#[cfg(test)]
mod plan_tests;
mod post;
#[cfg(test)]
mod post_tests;
mod progress;
mod reviewers;
pub use reviewers::{CommentReviewer, LocalReviewer, Reviewers};
mod stats;
#[cfg(test)]
mod stats_tests;
mod status;
#[cfg(test)]
mod testkit;
#[cfg(test)]
mod tests;
mod writers;
#[cfg(test)]
mod writers_tests;

use ob_cmd::{Exit, Io};
use ob_env::Env;
use ob_forge::Forge;
use ob_proto::state::{Standing, record_standing};
use ob_proto::state_view::{self, StateError, Workspaces};
use ob_provider::Registry;
use serde_json::Value;
use std::path::Path;

use ob_findings::held::{Held, Read, Which, kept, read_held, toggled, write_held};

const NOTES: &str = "notes.json";

const USERS: &str = "posting, approving and dismissing a review are the user's: run this from a terminal outside Claude";

const RETIRED: &str =
    "this is no longer a command to type: finish the review on the window's Reviews screen";

const USAGE: &str = "usage: overbridge review plan [--base <ref>] [--out <dir>] [--trigger ship-pr|review-pr|manual]
       overbridge review aggregate <dir> [--own | --theirs]
       overbridge review coderabbit <dir>
       overbridge review status <dir>
       overbridge review mark
       overbridge review hold <dir> [--summary <text>]
       overbridge review show [--ws <name>]
       overbridge review ask [--ws <name>] [--file <path>] [--line <n>] -- <question>
       overbridge review answer <id> --body <text>
       overbridge review draft --file <path> --line <n> [--left] --body <text> [--ws <name>]
       overbridge review draft --finding <id> --body <text> [--ws <name>]
       overbridge review draft <id> (--body <text> | --discard) [--ws <name>]
       overbridge review summary (--body <text> | --write) [--ws <name>]
       overbridge review toggle <id>...|all [--keep | --drop] [--at <held at>] [--ws <name>]
       overbridge review post [--request-changes] [--dry-run] [--force] [--at <held at>] [--rev <n>] [--ws <name>]
       overbridge review approve [--with-comments] [--dry-run] [--force] [--at <held at>] [--rev <n>] [--ws <name>]";

/// The refusal `overbridge: <message>` and exit 1.
pub(crate) fn fail(io: &mut Io<'_>, message: &str) -> Exit {
    drop(writeln!(io.err, "overbridge: {message}"));

    Exit::Code(1)
}

/// A command line that fits no subcommand.
pub(crate) fn usage(io: &mut Io<'_>) -> Exit {
    fail(io, USAGE)
}

/// What the command line of `show` and `toggle` says.
struct Args<'a> {
    ws: Option<&'a str>,
    keep: Option<bool>,
    at: Option<&'a str>,
    words: Vec<&'a str>,
}

/// The `--ws`, `--keep` and `--drop` flags and the words. None for any other flag, a `--ws` with no value, or both `--keep` and `--drop`.
fn parse<'a>(args: &[&'a str]) -> Option<Args<'a>> {
    let mut found = Args {
        ws: None,
        keep: None,
        at: None,
        words: Vec::new(),
    };
    let (mut keep, mut drop) = (false, false);
    let mut rest = args.iter().copied();

    while let Some(arg) = rest.next() {
        match arg {
            "--ws" => found.ws = Some(rest.next().filter(|value| !value.starts_with('-'))?),
            "--at" => found.at = Some(rest.next().filter(|value| !value.starts_with('-'))?),
            "--keep" => keep = true,
            "--drop" => drop = true,
            inline if inline.starts_with("--ws=") => found.ws = inline.strip_prefix("--ws="),
            flag if flag.starts_with('-') => return None,
            word => found.words.push(word),
        }
    }

    if keep && drop {
        return None;
    }
    found.keep = if keep {
        Some(true)
    } else {
        drop.then_some(false)
    };

    Some(found)
}

/// `state.json`; none when there is no file.
fn read_state(env: &Env) -> Result<Option<Value>, StateError> {
    state_view::read(std::fs::read_to_string(env.meta().join("state.json")))
}

/// The review environment `ws` holds in `state.json`: its truthy `review` value.
///
/// # Errors
/// The state or the workspace's record is damaged.
fn review_value(env: &Env, ws: &str) -> Result<Option<Value>, StateError> {
    let Some(state) = read_state(env)? else {
        return Ok(None);
    };
    let review = Workspaces::of(&state)?
        .record(ws)?
        .and_then(|record| record.fields().get("review"));

    Ok(review
        .filter(|review| match review {
            Value::Null | Value::Bool(false) => false,
            Value::String(text) => !text.is_empty(),
            Value::Number(number) => number.as_f64().is_some_and(|found| found != 0.0),
            Value::Bool(true) | Value::Array(_) | Value::Object(_) => true,
        })
        .cloned())
}

/// The PR under review in `ws`: its `owner/name` and number. None when it is not a review environment or the record is not that shape.
fn review_of(env: &Env, ws: &str) -> Result<Option<(String, i64)>, StateError> {
    Ok(review_value(env, ws)?.and_then(|review| {
        Some((
            review.get("slug")?.as_str()?.to_owned(),
            review.get("pr")?.as_i64()?,
        ))
    }))
}

/// What `ws` with no agent is, in words.
fn held_word(env: &Env, ws: &str) -> String {
    let meta = env.meta();
    let standing = || -> Result<Option<Standing>, StateError> {
        let Some(state) = read_state(env)? else {
            return Ok(None);
        };

        Ok(Workspaces::of(&state)?.record(ws)?.and_then(|record| {
            record_standing(record.fields(), |armada| ob_fs::armada_items(&meta, armada))
        }))
    };

    standing().map_or_else(
        |fault| format!("in an unknown state ({fault})"),
        |found| found.unwrap_or(Standing::Iceboxed).phrase().to_owned(),
    )
}

/// Whether `ws` is iceboxed with no agent running. A damaged state counts as iceboxed, so nothing is asked of an
/// agent that may not be there.
fn asleep(env: &Env, ws: &str) -> bool {
    let iceboxed = || -> Result<bool, StateError> {
        let Some(state) = read_state(env)? else {
            return Ok(false);
        };

        Ok(Workspaces::of(&state)?
            .record(ws)?
            .is_some_and(|record| record.has("iceboxed")))
    };

    !ob_proc::tree::runs_agent(ws) && iceboxed().unwrap_or(true)
}

/// The review environment a command acts on: `--ws`, else the workspace it runs in.
///
/// # Errors
/// Why there is none: none was named, or the state is damaged.
fn target(env: &Env, asked: Option<&str>) -> Result<String, String> {
    let name = asked
        .map(str::to_owned)
        .or_else(|| env.name.clone())
        .filter(|name| !name.is_empty())
        .ok_or(NAME_ONE)?;

    match review_value(env, &name) {
        Ok(Some(_)) => Ok(name),
        Ok(None) => Err(NAME_ONE.to_owned()),
        Err(fault) => Err(fault.to_string()),
    }
}

/// The held findings, one line each, marked `x` when the review sends them.
fn show_text(held: &Held) -> String {
    let rows = held.findings.iter().map(|found| {
        format!(
            "[{}] {} {} {}:{} {}",
            if found.keep { "x" } else { " " },
            found.id,
            found.severity.name(),
            found.file,
            found.line,
            found.summary
        )
    });
    let heading = format!(
        "{}#{} ({}/{} will be sent)",
        held.slug,
        held.pr,
        kept(held),
        held.findings.len()
    );

    std::iter::once(heading)
        .chain(std::iter::once(held.summary.clone()))
        .chain(rows)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn print(io: &mut Io<'_>, text: &str) -> Exit {
    match writeln!(io.out, "{text}") {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}

const NAME_ONE: &str = "name a review environment with --ws <name>";

fn show(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(asked) = parse(args)
        .filter(|asked| asked.words.is_empty() && asked.keep.is_none() && asked.at.is_none())
    else {
        return usage(io);
    };
    let ws = match target(env, asked.ws) {
        Ok(ws) => ws,
        Err(why) => return fail(io, &why),
    };

    match read_held(&env.meta(), &ws) {
        Read::Held(found) => print(io, &show_text(&found)),
        Read::NotHeld => print(io, &format!("nothing is held for {ws}")),
        Read::Declined => fail(io, &format!("the feedback held for {ws} cannot be read")),
    }
}

/// The ids a toggle names: `all` alone, or whole numbers in plain digits. A word that is not one names no finding.
fn ids_of(words: &[&str]) -> Which {
    if words == ["all"] {
        return Which::All;
    }

    Which::Ids(
        words
            .iter()
            .map(|word| {
                if word.is_empty() || !word.bytes().all(|byte| byte.is_ascii_digit()) {
                    -1
                } else {
                    word.parse().unwrap_or(-1)
                }
            })
            .collect(),
    )
}

fn toggle(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(asked) = parse(args).filter(|asked| !asked.words.is_empty()) else {
        return usage(io);
    };
    let which = ids_of(&asked.words);
    let ws = match target(env, asked.ws) {
        Ok(ws) => ws,
        Err(why) => return fail(io, &why),
    };
    let meta = env.meta();
    let Some(_held) = hold::lock(&meta) else {
        return fail(
            io,
            &format!("the feedback held for {ws} is busy: try again"),
        );
    };
    let current = match read_held(&meta, &ws) {
        Read::Held(current) => current,
        Read::NotHeld => return fail(io, &format!("nothing is held for {ws}")),
        Read::Declined => {
            return fail(io, &format!("the feedback held for {ws} cannot be read"));
        }
    };

    if asked.at.is_some_and(|at| at != current.at) {
        return fail(
            io,
            &format!("the feedback for {ws} was held again: read it before toggling"),
        );
    }

    if let Which::Ids(ids) = &which
        && ids
            .iter()
            .any(|id| !current.findings.iter().any(|found| found.id == *id))
    {
        return fail(io, &format!("unknown finding in {}", asked.words.join(" ")));
    }
    let next = toggled(&current, &which, asked.keep);

    if !write_held(&meta, &ws, &next) {
        return fail(io, &format!("could not write the feedback held for {ws}"));
    }
    if let Err(why) = record_choices(&meta, &ws, &next, &which, io.now_ms) {
        drop(writeln!(
            io.err,
            "overbridge: the choice was not recorded: {why}"
        ));
    }

    print(io, &show_text(&next))
}

/// The findings store's record of what the user chose for each finding `which` names.
fn record_choices(
    meta: &Path,
    ws: &str,
    held: &Held,
    which: &Which,
    now: u64,
) -> Result<(), ob_findings::human::StoreError> {
    let chosen: Vec<(String, bool)> = held
        .findings
        .iter()
        .filter(|found| match which {
            Which::All => true,
            Which::Ids(ids) => ids.contains(&found.id),
        })
        .map(|found| {
            let id = writers::finding_id(
                &found.persona,
                found.severity.name(),
                &found.file,
                found.line,
                &found.summary,
            );

            (id, found.keep)
        })
        .collect();

    let dropped: Vec<_> = chosen
        .iter()
        .filter(|(_, keep)| !keep)
        .map(|(id, _)| {
            let disposition = ob_fs::outcome::Disposition::Dismissed;

            (id.as_str(), disposition, Some("user-dropped"))
        })
        .collect();
    // best effort: the findings store is the record that gates a ship
    drop(ob_fs::outcome::dispose(
        meta,
        ws,
        now,
        ob_fs::outcome::Decider::You,
        &dropped,
    ));

    ob_findings::human::record_decisions(meta, ws, now, &chosen)
}

/// `review plan`, reading the work item through `issue`.
pub fn run_plan(
    env: &Env,
    linked: (Registry, Reviewers),
    args: &[&str],
    io: &mut Io<'_>,
    reads: &Reads<'_>,
) -> Exit {
    plan::run(env, linked, args, io, reads)
}

/// Run `review <words>` (the words after `review`).
pub fn run(
    env: &Env,
    linked: (Registry, Reviewers, Forge),
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let from_action = std::env::var(ob_action::LOCAL_VAR).ok();
    let agent = ob_cmd::is_agent;

    if refused(args, ob_proc::next_major(), from_action.as_deref(), &agent) {
        return fail(io, RETIRED);
    }

    run_as(env, linked, args, io, &agent)
}

/// Whether `args` name a verb the next major retired, typed rather than run by a window action.
fn refused(
    args: &[&str],
    next_major: bool,
    from_action: Option<&str>,
    under_agent: &dyn Fn() -> bool,
) -> bool {
    let typed = next_major && from_action.is_none_or(str::is_empty);

    matches!(args, [verb, ..] if typed && retired(verb, under_agent))
}

/// Whether the next major leaves `verb` to the window's actions. An agent still stores the overall
/// comment when asked.
fn retired(verb: &str, under_agent: &dyn Fn() -> bool) -> bool {
    match verb {
        "toggle" | "post" | "approve" | "draft" => true,
        "summary" => !under_agent(),
        _ => false,
    }
}

/// `run` with the agent check injected.
///
/// Held feedback is the user's: under an agent `toggle`, `post` and `approve` are refused (an agent can clear
/// `CLAUDECODE`, but not the `claude` process it runs under).
fn run_as(
    env: &Env,
    (providers, reviewers, forge): (Registry, Reviewers, Forge),
    args: &[&str],
    io: &mut Io<'_>,
    under_agent: &dyn Fn() -> bool,
) -> Exit {
    match args {
        ["status", rest @ ..] => status::run(rest, reviewers.local, io),
        ["show", rest @ ..] => show(env, rest, io),
        ["plan", rest @ ..] => {
            let reads = Reads {
                named: &|_, _, _, _| None,
                issue: &|_, _, _| None,
                disabled: &|_| Vec::new(),
            };

            plan::run(env, (providers, reviewers), rest, io, &reads)
        }
        ["outcome", rest @ ..] => outcome::run(env, rest, io),
        ["aggregate", rest @ ..] => aggregate_run::run(env, reviewers, rest, io),
        ["stats", rest @ ..] => stats::run(env, rest, io),
        ["hold", rest @ ..] => hold::run(env, rest, io, &hold::head_of),
        ["answer", rest @ ..] => ask::answer(env, rest, io),
        ["toggle" | "post" | "approve" | "ask" | "draft", ..] if under_agent() => fail(io, USERS),
        ["draft", rest @ ..] => draft::draft(env, rest, io),
        ["summary", rest @ ..] => {
            draft::summary(env, rest, io, under_agent(), &|ws| asleep(env, ws))
        }
        ["ask", rest @ ..] => ask::ask(env, rest, io, &|ws| asleep(env, ws)),
        ["mark", rest @ ..] => mark::run(env, rest, io, &mark::process()),
        ["post", rest @ ..] => post::run(env, false, rest, io, (&post::process, forge)),
        ["approve", rest @ ..] => post::run(env, true, rest, io, (&post::process, forge)),
        ["toggle", rest @ ..] => toggle(env, rest, io),
        [verb, rest @ ..] => match reviewers.local.iter().find(|one| one.id == *verb) {
            Some(one) => (one.run)(env, rest, io),
            None => usage(io),
        },
        [] => usage(io),
    }
}
