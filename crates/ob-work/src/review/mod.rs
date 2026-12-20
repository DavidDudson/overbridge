//! `overbridge review status|show|toggle`: the panel's reviewer outputs and the feedback held for the user (`src/review-cmd.ts`, `src/review-run.ts`).
//!
//! Anything that is not a plain, valid use of these three (an unknown flag, a missing review environment, an id that is not a plain number,
//! a held file this port reads differently) is `Exit::Fallback`: the TypeScript CLI words the error.

mod coderabbit;
mod coderabbit_run;
#[cfg(test)]
mod coderabbit_tests;
pub(crate) mod facts;
mod glob;
#[cfg(test)]
mod glob_tests;
pub(crate) mod held;
mod hold;
#[cfg(test)]
mod hold_tests;
mod mark;
#[cfg(test)]
mod mark_tests;
mod outcome;
#[cfg(test)]
mod outcome_tests;
mod panel;
mod persona;
mod plan;
#[cfg(test)]
mod plan_tests;
mod post;
#[cfg(test)]
mod post_tests;
mod aggregate;
mod aggregate_out;
#[cfg(test)]
mod aggregate_tests;
mod aggregate_run;
mod infer;
mod infer_run;
#[cfg(test)]
mod infer_tests;
mod locale;
mod stats;
mod writers;
#[cfg(test)]
mod writers_tests;
#[cfg(test)]
mod stats_tests;
mod status;
#[cfg(test)]
mod tests;

use ob_cli::Env;
use serde_json::Value;

use self::held::{Held, Read, Which, kept, read_held, toggled, write_held};
use crate::{Exit, Io};

/// What the command line of `show` and `toggle` says.
struct Args<'a> {
    ws: Option<&'a str>,
    keep: Option<bool>,
    words: Vec<&'a str>,
}

/// The `--ws`, `--keep` and `--drop` flags and the words. None for any other flag, a `--ws` with no value, or both `--keep` and `--drop`.
fn parse<'a>(args: &[&'a str]) -> Option<Args<'a>> {
    let mut found = Args {
        ws: None,
        keep: None,
        words: Vec::new(),
    };
    let (mut keep, mut drop) = (false, false);
    let mut rest = args.iter().copied();

    while let Some(arg) = rest.next() {
        match arg {
            "--ws" => found.ws = Some(rest.next().filter(|value| !value.starts_with('-'))?),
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

/// The review environment `ws` holds in `state.json`: its truthy `review` value.
fn review_value(env: &Env, ws: &str) -> Option<Value> {
    let raw = std::fs::read_to_string(env.meta().join("state.json")).ok()?;
    let state = serde_json::from_str::<Value>(&raw).ok()?;
    let review = state.get("workspaces")?.get(ws)?.get("review")?.clone();
    let truthy = match &review {
        Value::Null | Value::Bool(false) => false,
        Value::String(text) => !text.is_empty(),
        Value::Number(number) => number.as_f64().is_some_and(|found| found != 0.0),
        Value::Bool(true) | Value::Array(_) | Value::Object(_) => true,
    };

    truthy.then_some(review)
}

/// Whether `ws` is a review environment in `state.json`.
fn is_review_environment(env: &Env, ws: &str) -> bool {
    review_value(env, ws).is_some()
}

/// The PR under review in `ws`: its `owner/name` and number. None when it is not a review environment or the record is not that shape.
fn review_of(env: &Env, ws: &str) -> Option<(String, i64)> {
    let review = review_value(env, ws)?;

    Some((
        review.get("slug")?.as_str()?.to_owned(),
        review.get("pr")?.as_i64()?,
    ))
}

/// The review environment a command acts on: `--ws`, else the workspace it runs in.
fn target(env: &Env, asked: Option<&str>) -> Option<String> {
    let name = asked.map(str::to_owned).or_else(|| env.name.clone())?;

    (!name.is_empty() && is_review_environment(env, &name)).then_some(name)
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

fn show(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(asked) = parse(args).filter(|asked| asked.words.is_empty() && asked.keep.is_none())
    else {
        return Exit::Fallback;
    };
    let Some(ws) = target(env, asked.ws) else {
        return Exit::Fallback;
    };

    match read_held(&env.meta(), &ws) {
        Read::Held(found) => print(io, &show_text(&found)),
        Read::NotHeld => print(io, &format!("nothing is held for {ws}")),
        Read::Declined => Exit::Fallback,
    }
}

/// The ids a toggle names: `all` alone, or whole numbers in plain digits (JavaScript's `Number` also reads padding, exponents and hex).
fn ids_of(words: &[&str]) -> Option<Which> {
    if words == ["all"] {
        return Some(Which::All);
    }
    let mut ids = Vec::new();

    for word in words {
        if word.is_empty() || !word.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        ids.push(word.parse().ok()?);
    }

    (!ids.is_empty()).then_some(Which::Ids(ids))
}

fn toggle(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(asked) = parse(args) else {
        return Exit::Fallback;
    };
    let Some(which) = ids_of(&asked.words) else {
        return Exit::Fallback;
    };
    let Some(ws) = target(env, asked.ws) else {
        return Exit::Fallback;
    };
    let meta = env.meta();
    let Read::Held(current) = read_held(&meta, &ws) else {
        return Exit::Fallback;
    };

    if let Which::Ids(ids) = &which
        && ids
            .iter()
            .any(|id| !current.findings.iter().any(|found| found.id == *id))
    {
        return Exit::Fallback;
    }
    let next = toggled(&current, &which, asked.keep);

    if !write_held(&meta, &ws, &next) {
        return Exit::Fallback;
    }

    print(io, &show_text(&next))
}

/// Run `review <words>` (the words after `review`).
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    run_as(env, args, io, &crate::audited::is_agent)
}

/// `run` with the agent check injected. Changing held feedback is the user's: under an agent a `toggle` is left to TypeScript,
/// which refuses it (an agent can clear `CLAUDECODE`, but not the `claude` process it runs under).
fn run_as(env: &Env, args: &[&str], io: &mut Io<'_>, under_agent: &dyn Fn() -> bool) -> Exit {
    match args {
        ["status", rest @ ..] => status::run(rest, io),
        ["show", rest @ ..] => show(env, rest, io),
        ["plan", rest @ ..] => plan::run(env, rest, io),
        ["coderabbit", rest @ ..] => coderabbit_run::run(env, rest, io),
        ["outcome", rest @ ..] => outcome::run(env, rest, io),
        ["aggregate", rest @ ..] => aggregate_run::run(env, rest, io),
        ["stats", rest @ ..] => stats::run(env, rest, io),
        ["hold", rest @ ..] => hold::run(env, rest, io, &hold::head_of),
        ["toggle" | "post" | "approve", ..] if under_agent() => Exit::Fallback,
        ["mark", rest @ ..] => mark::run(env, rest, io, &mark::process()),
        ["post", rest @ ..] => post::run(env, false, rest, io, &post::process),
        ["approve", rest @ ..] => post::run(env, true, rest, io, &post::process),
        ["toggle", rest @ ..] => toggle(env, rest, io),
        _ => Exit::Fallback,
    }
}
