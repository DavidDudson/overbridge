//! `overbridge automation`: read the log of what overbridge did on its own.

use std::path::Path;

use ob_argv::{ArgError, Opt, Parsed};
use ob_automation::{AutomationSection, Cursor, CursorError, Entry, Log, Outcome, Page, Query};
use ob_section::Section as _;
use ob_units::{Count, Duration, Millis};

use crate::env::Env;

const USAGE: &str = "usage: overbridge automation [--since <age>] [--until <age>] [--ws <name>] [--action <name>] \
                     [--outcome done|failed|skipped|no-op] [--limit <n>] [--cursor <next>] [--json]";

const OPTIONS: [Opt; 8] = [
    Opt {
        name: "--since",
        value: true,
    },
    Opt {
        name: "--until",
        value: true,
    },
    Opt {
        name: "--ws",
        value: true,
    },
    Opt {
        name: "--action",
        value: true,
    },
    Opt {
        name: "--outcome",
        value: true,
    },
    Opt {
        name: "--limit",
        value: true,
    },
    Opt {
        name: "--cursor",
        value: true,
    },
    Opt {
        name: "--json",
        value: false,
    },
];

#[derive(Debug)]
pub(crate) enum Failure {
    Args(ArgError),
    Usage,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Args(err) => write!(out, "{err}"),
            Self::Usage => out.write_str(USAGE),
        }
    }
}

impl From<CursorError> for Failure {
    fn from(_: CursorError) -> Self {
        Self::Usage
    }
}

pub(crate) fn run(env: &Env, args: &[&str]) -> Result<String, Failure> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let now = Millis::from(u64::try_from(now.as_millis()).unwrap_or(u64::MAX));
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let parsed = ob_argv::parse(&args, &OPTIONS).map_err(Failure::Args)?;
    let query = query(&parsed, now)?;
    let page = Log::new(&env.meta(), section(&env.root)).page(&query);

    Ok(if parsed.flag("--json") {
        json(&page)
    } else {
        text(&page)
    })
}

/// The log that a part of overbridge records its own actions in, bounded as the root `config.yml` says.
#[must_use]
pub fn automation_log(root: &Path, meta: &Path) -> Log {
    Log::new(meta, section(root))
}

/// The defaults with no root config. A broken one drops nothing, so a typo cannot prune history the user asked to keep;
/// other commands report the break.
fn section(root: &Path) -> AutomationSection {
    match std::fs::read_to_string(root.join("config.yml")) {
        Ok(text) => ob_config::parse_yaml(&text, "config.yml")
            .ok()
            .and_then(|top| AutomationSection::load(&top).ok())
            .unwrap_or_else(AutomationSection::keep_all),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => AutomationSection::default(),
        Err(_) => AutomationSection::keep_all(),
    }
}

/// `--since 2h` and `--until 1h` are ages before `now`.
fn query(parsed: &Parsed, now: Millis) -> Result<Query, Failure> {
    if !parsed.positionals().is_empty() {
        return Err(Failure::Usage);
    }
    let ago = |name| {
        parsed
            .value(name)
            .map(|text| {
                let age = text.parse::<Duration>().ok().ok_or(Failure::Usage)?;

                Ok::<Millis, Failure>(now.checked_sub(age.millis()).unwrap_or_default())
            })
            .transpose()
    };
    let owned = |name| parsed.value(name).map(str::to_owned);

    Ok(Query {
        since: ago("--since")?,
        until: ago("--until")?,
        workspace: owned("--ws"),
        action: owned("--action"),
        outcome: parsed
            .value("--outcome")
            .map(|word| {
                Outcome::ALL
                    .into_iter()
                    .find(|outcome| outcome.word() == word)
                    .ok_or(Failure::Usage)
            })
            .transpose()?,
        limit: parsed
            .value("--limit")
            .map(|text| text.parse().ok().ok_or(Failure::Usage))
            .transpose()?,
        cursor: parsed
            .value("--cursor")
            .map(str::parse::<Cursor>)
            .transpose()?,
    })
}

fn json(page: &Page) -> String {
    let next = page.next.as_ref().map(ToString::to_string);
    let value = serde_json::json!({ "entries": page.entries, "next": next });

    format!("{value}\n")
}

fn text(page: &Page) -> String {
    if page.entries.is_empty() {
        return "no automation entries\n".to_owned();
    }
    let older = page
        .next
        .iter()
        .map(|next| format!("older: --cursor {next}"));

    page.entries
        .iter()
        .map(row)
        .chain(older)
        .map(|line| line + "\n")
        .collect()
}

fn row(entry: &Entry) -> String {
    let times = (entry.times() > Count::from(1))
        .then(|| format!("x{} until {}", entry.times(), stamp(entry.at)));
    let parts = [
        Some(stamp(entry.first.unwrap_or(entry.at))),
        Some(entry.outcome.word().to_owned()),
        Some(format!("{}/{}", entry.trigger, entry.action)),
        entry.workspace.as_ref().map(|ws| format!("ws={ws}")),
        entry.repo.as_ref().map(|repo| format!("repo={repo}")),
        entry.target.clone(),
        times,
        Some(entry.reason.clone()).filter(|reason| !reason.is_empty()),
    ];

    parts.into_iter().flatten().collect::<Vec<_>>().join("  ")
}

fn stamp(ms: u64) -> String {
    i64::try_from(ms)
        .ok()
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map_or_else(|| ms.to_string(), |time| time.to_string())
}
