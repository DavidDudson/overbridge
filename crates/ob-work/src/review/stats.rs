//! `overbridge review stats`: every reviewer's panels over the last `--days`, then the findings the panels recorded (`reviewStatsText` of `src/review-run.ts`).
//!
//! An option this command does not take (an unknown flag, a missing value, a word) prints the usage.

use ob_cli::Env;
use ob_history::views::ReviewWindow;

use crate::skill::refuse;
use crate::{Exit, Io};

/// The window `review stats` reads when `--days` is not given.
const DEFAULT_DAYS: f64 = 30.0;

/// What `findings stats` prints for a window with nothing in it: the report then ends here, as TypeScript's does.
const NO_FINDINGS: &str = "No review findings recorded in the last";

#[derive(Default)]
struct Ask<'a> {
    days: Option<&'a str>,
    repo: Option<&'a str>,
    ws: Option<&'a str>,
    json: bool,
}

/// The four flags; none for any other flag, a flag with no value, or a word.
fn parse<'a>(args: &[&'a str]) -> Option<Ask<'a>> {
    let mut ask = Ask::default();
    let mut rest = args.iter().copied();

    while let Some(arg) = rest.next() {
        let value = |name: &str, rest: &mut dyn Iterator<Item = &'a str>| {
            arg.strip_prefix(name)
                .and_then(|tail| tail.strip_prefix('='))
                .or_else(|| (arg == name).then(|| rest.next()).flatten())
                .filter(|text| !text.starts_with('-'))
        };

        match arg {
            "--json" => ask.json = true,
            _ if arg.starts_with("--days") => ask.days = Some(value("--days", &mut rest)?),
            _ if arg.starts_with("--repo") => ask.repo = Some(value("--repo", &mut rest)?),
            _ if arg.starts_with("--ws") => ask.ws = Some(value("--ws", &mut rest)?),
            _ => return None,
        }
    }

    Some(ask)
}

/// `--days` as a whole number above 0.
fn days_of(text: Option<&str>) -> Result<f64, String> {
    let Some(given) = text else {
        return Ok(DEFAULT_DAYS);
    };

    given
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|days| days.is_finite() && days.fract() == 0.0 && *days > 0.0)
        .ok_or_else(|| format!("--days {given}: expected a whole number of days above 0"))
}

pub(super) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(ask) = parse(args) else {
        return super::usage(io);
    };
    let days = match days_of(ask.days) {
        Ok(days) => days,
        Err(message) => return refuse(io, &message),
    };
    let meta = env.meta();
    let window = ReviewWindow {
        now: ob_history::num::to_f64(io.now_ms),
        days,
        ws: ask.ws,
        repo: ask.repo,
        json: ask.json,
    };
    let Ok(report) = ob_history_native::review_stats(&env.root, &meta, &window) else {
        return super::fail(io, "could not read the review history");
    };

    if ask.json {
        return print(io, &report);
    }
    let shown = days.to_string();
    let mut words = vec![
        "findings".to_owned(),
        "stats".to_owned(),
        "--days".to_owned(),
        shown,
    ];

    for (flag, value) in [("--ws", ask.ws), ("--repo", ask.repo)] {
        if let Some(value) = value {
            words.extend([flag.to_owned(), value.to_owned()]);
        }
    }
    let findings = ob_findings::run(
        &words,
        &ob_findings::Env {
            meta: &meta,
            name: None,
            now_ms: io.now_ms,
        },
    )
    .filter(|reply| reply.code == 0 && !reply.stdout.starts_with(NO_FINDINGS));

    match findings {
        Some(reply) => print(
            io,
            &format!("{report}\n\n{}", reply.stdout.trim_end_matches('\n')),
        ),
        None => print(io, &report),
    }
}

fn print(io: &mut Io<'_>, text: &str) -> Exit {
    match writeln!(io.out, "{text}") {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}
