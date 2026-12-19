//! `overbridge review outcome <dir> [--fixed ids] [--skipped ids] [--confirmed ids] [--contradicted ids]`: record what became of the panel's findings
//! (`reviewOutcome` in `src/review-run.ts`). Appends a `review-outcome` record to the workspace's history, a disposition per fixed finding to its findings
//! file, and adds the fixed count to the progress facts.
//!
//! Anything but a plain run (another flag, no workspace, a missing or odd plan or aggregate, an id the panel did not report, no ids, a config that does not
//! load, a facts file with a number JavaScript prints differently) is `Exit::Fallback`, before anything is written.

use std::collections::BTreeSet;
use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::Path;

use ob_cli::Env;
use serde_json::{Value, json};

use super::{facts, print};
use crate::{Exit, Io};

/// A history file is cut to its newest half past this size.
const HISTORY_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The note a fixed finding's disposition carries.
const FIXED_NOTE: &str = "fixed in the mob-review apply step";

/// The outcome flags in the order the record lists them.
const OUTCOMES: [(&str, &str); 4] = [
    ("--fixed", "fixed"),
    ("--skipped", "skipped"),
    ("--confirmed", "confirmed"),
    ("--contradicted", "contradicted"),
];

struct Ask<'a> {
    dir: &'a str,
    /// The ids per outcome, in `OUTCOMES` order.
    sets: Vec<Vec<&'a str>>,
}

/// The folder and the four id lists. None for any other flag, a flag with no value, or not exactly one folder.
fn parse<'a>(args: &[&'a str]) -> Option<Ask<'a>> {
    let mut dirs = Vec::new();
    let mut sets = vec![Vec::new(); OUTCOMES.len()];
    let mut rest = args.iter().copied();

    while let Some(arg) = rest.next() {
        let named = OUTCOMES.iter().position(|(flag, _)| {
            arg == *flag
                || arg
                    .strip_prefix(flag)
                    .is_some_and(|tail| tail.starts_with('='))
        });

        if let Some(slot) = named {
            let flag = OUTCOMES.get(slot)?.0;
            let value = arg
                .strip_prefix(flag)
                .and_then(|tail| tail.strip_prefix('='))
                .or_else(|| rest.next().filter(|text| !text.starts_with('-')))?;

            *sets.get_mut(slot)? = value
                .split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .collect();
        } else if arg.starts_with('-') {
            return None;
        } else {
            dirs.push(arg);
        }
    }

    match dirs.as_slice() {
        [dir] => Some(Ask { dir, sets }),
        _ => None,
    }
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// `runId`: when the plan started in base 36, then the first seven characters of its head, else its branch, else `x`.
fn run_id(plan: &Value) -> Option<String> {
    let started = plan
        .get("startedAt")?
        .as_u64()
        .filter(|at| *at < (1 << 53))?;
    let scope = plan.get("scope");
    let named = |key: &str| {
        scope
            .and_then(|found| found.get(key))
            .and_then(Value::as_str)
    };
    let from = named("head").or_else(|| named("branch")).unwrap_or("x");
    let mut digits = Vec::new();
    let mut left = started;

    while left > 0 {
        digits.push(char::from_digit(u32::try_from(left % 36).ok()?, 36)?);
        left /= 36;
    }
    let base36: String = if digits.is_empty() {
        "0".to_owned()
    } else {
        digits.iter().rev().collect()
    };

    Some(format!(
        "{base36}-{}",
        from.chars().take(7).collect::<String>()
    ))
}

/// Whether the repo at `top` records its panels (`review.record`, true unless its config says no). None when the config does not load.
fn records(env: &Env, top: &str) -> Option<bool> {
    let layers = ob_config::load_root_layers(&env.root.join("config.yml")).ok()?;
    let name = Path::new(top).file_name()?.to_str()?;
    let config = ob_config::load_config_file(
        &Path::new(top).join("overbridge.yml"),
        Some(name),
        &layers,
        None,
    )
    .ok()?;

    Some(
        config
            .get("review")
            .and_then(|review| review.get("record"))
            .and_then(Value::as_bool)
            .unwrap_or(true),
    )
}

/// `safeName`: anything but a word character, `@`, `.` or `-` becomes `_`.
fn safe_name(ws: &str) -> String {
    ws.chars()
        .map(|found| {
            if found.is_ascii_alphanumeric() || matches!(found, '_' | '@' | '.' | '-') {
                found
            } else {
                '_'
            }
        })
        .collect()
}

fn append(dir: &Path, ws: &str, lines: &[Value]) -> bool {
    if lines.is_empty() {
        return true;
    }
    let made = dir.is_dir()
        || DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .is_ok();

    made && ob_fs::append(&dir.join(format!("{}.jsonl", safe_name(ws))), lines).is_ok()
}

/// Cut a history file past `HISTORY_MAX_BYTES` to its newest half.
fn cut_history(file: &Path) {
    if std::fs::metadata(file).is_ok_and(|found| found.len() > HISTORY_MAX_BYTES)
        && let Ok(text) = std::fs::read_to_string(file)
    {
        let lines: Vec<&str> = text.split('\n').filter(|row| !row.is_empty()).collect();
        let kept = lines.get(lines.len() / 2..).unwrap_or_default().join("\n");

        drop(std::fs::write(file, format!("{kept}\n")));
    }
}

pub(super) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(ask) = parse(args) else {
        return Exit::Fallback;
    };
    let Some(ws) = env.name.as_deref().filter(|name| !name.is_empty()) else {
        return Exit::Fallback;
    };
    let dir = Path::new(ask.dir);
    let (Some(plan), Some(aggregate)) = (
        read_json(&dir.join("plan.json")),
        read_json(&dir.join("aggregate.json")),
    ) else {
        return Exit::Fallback;
    };
    let Some(run) = run_id(&plan) else {
        return Exit::Fallback;
    };
    let known: BTreeSet<&str> = aggregate
        .get("findings")
        .and_then(Value::as_array)
        .map_or_default(|found| {
            found
                .iter()
                .filter_map(|one| one.get("id")?.as_str())
                .collect()
        });
    let mut outcomes = Vec::new();

    for ((_, outcome), ids) in OUTCOMES.iter().zip(&ask.sets) {
        for id in ids {
            if !known.contains(id) {
                return Exit::Fallback;
            }
            outcomes.push(json!({ "id": id, "outcome": outcome }));
        }
    }

    if outcomes.is_empty() {
        return Exit::Fallback;
    }
    let top = crate::git::run(&env.cwd, &["rev-parse", "--show-toplevel"]).unwrap_or_default();
    let record = if top.is_empty() {
        Some(true)
    } else {
        records(env, &top)
    };
    let Some(record) = record else {
        return Exit::Fallback;
    };
    let fixed = ask.sets.first().map_or_default(Vec::as_slice);
    let meta = env.meta();
    let fixed_count = u64::try_from(fixed.iter().collect::<BTreeSet<_>>().len()).unwrap_or(0);

    if fixed_count > 0 && !facts::record_fixed(&meta, ws, fixed_count) {
        return Exit::Fallback;
    }

    if record {
        let entry =
            json!({ "kind": "review-outcome", "at": io.now_ms, "run": run, "outcomes": outcomes });

        if !append(&meta.join("history"), ws, &[entry]) {
            return Exit::Fallback;
        }
        cut_history(
            &meta
                .join("history")
                .join(format!("{}.jsonl", safe_name(ws))),
        );
    }
    let dispositions: Vec<Value> = fixed
        .iter()
        .map(|id| {
            json!({ "kind": "disposition", "at": io.now_ms, "ws": ws, "id": id, "outcome": "actioned", "note": FIXED_NOTE, "by": "review-outcome" })
        })
        .collect();

    if !append(&meta.join("findings"), ws, &dispositions) {
        drop(writeln!(
            io.err,
            "overbridge review: could not record the fixed findings"
        ));
    }

    print(io, &format!("recorded {} outcome(s)", outcomes.len()))
}
