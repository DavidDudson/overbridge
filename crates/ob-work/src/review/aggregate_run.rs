//! `overbridge review aggregate <dir> [--own | --theirs]`: merge the persona outputs in `dir`, save `aggregate.json`, and record the panel in the
//! workspace's history, findings store and progress facts (`reviewAggregate` in `src/review-run.ts`).
//!
//! Anything but a plain run is `Exit::Fallback`, decided before a byte is written: another flag, a plan or output this port reads differently, a config that
//! does not load, a facts file with a number JavaScript prints differently, or a panel that may settle an earlier panel's findings (that inference is TypeScript's).

use std::path::Path;
use std::time::UNIX_EPOCH;

use ob_cli::Env;
use serde_json::Value;


use super::aggregate::{Aggregate, Input, Output, Plan, aggregate};
use super::aggregate_out::{tally_values, to_value};
use super::writers::{
    Full, PanelMeta, RecordMeta, append_findings, append_history, findings_to_fix, panel_records, review_record, safe_name,
};
use super::{facts, outcome, print};
use crate::{Exit, Io};

/// A previous panel older than this is not settled by a later one.
const INFER_MAX_AGE_MS: u64 = 3 * 24 * 60 * 60 * 1000;

struct Ask<'a> {
    dir: &'a str,
    own: Option<bool>,
}

/// The folder and the ownership flag. None for any other flag, both flags, or not exactly one folder.
fn parse<'a>(args: &[&'a str]) -> Option<Ask<'a>> {
    let mut dirs = Vec::new();
    let (mut own, mut theirs) = (false, false);

    for arg in args {
        match *arg {
            "--own" => own = true,
            "--theirs" => theirs = true,
            flag if flag.starts_with('-') => return None,
            dir => dirs.push(dir),
        }
    }

    match dirs.as_slice() {
        [dir] if !(own && theirs) => Some(Ask {
            dir,
            own: if own { Some(true) } else { theirs.then_some(false) },
        }),
        _ => None,
    }
}

fn read_text(path: &Path) -> Option<String> {
    if path.exists() {
        std::fs::read_to_string(path).ok()
    } else {
        Some(String::new())
    }
}

/// When the file was written, in milliseconds, as Node reports `mtimeMs`.
fn mtime_ms(path: &Path) -> Option<f64> {
    let since = std::fs::metadata(path).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    let secs = u32::try_from(since.as_secs()).ok()?;

    let whole = f64::from(secs) * 1000.0;
    let part = f64::from(since.subsec_nanos()) / 1e6;

    Some(whole + part)
}

/// The persona outputs in `dir`, by name in UTF-16 order, as `readdirSync(dir).filter(...).toSorted()` lists them.
fn outputs(dir: &Path) -> Option<Vec<Output>> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect::<Option<_>>()?;

    names.retain(|name| name.strip_suffix(".json").is_some() && name != "plan.json" && name != "aggregate.json");
    names.sort_by_key(|name| name.encode_utf16().collect::<Vec<u16>>());

    names
        .into_iter()
        .map(|file| {
            let path = dir.join(&file);

            Some(Output {
                text: std::fs::read_to_string(&path).ok()?,
                mtime_ms: mtime_ms(&path),
                file,
            })
        })
        .collect()
}

/// Whether the panel just aggregated might settle findings of the last one on this branch. That bookkeeping is TypeScript's, so a history that might call for it
/// sends the whole command there: any recent own panel of another run and tree with a change request still open.
fn may_infer(meta: &Path, ws: &str, record: &Value, now: u64) -> bool {
    let (Some(run), Some(tree)) = (
        record.get("run").and_then(Value::as_str),
        record.get("tree").and_then(Value::as_str),
    ) else {
        return false;
    };
    let file = meta.join("history").join(format!("{}.jsonl", safe_name(ws)));
    let Ok(text) = std::fs::read_to_string(file) else {
        return false;
    };

    text.lines()
        .filter_map(|row| serde_json::from_str::<Value>(row).ok())
        .filter(|one| one.get("kind").and_then(Value::as_str) == Some("review"))
        .filter(|one| one.get("own").and_then(Value::as_bool) == Some(true))
        .filter(|one| one.get("run").and_then(Value::as_str).is_some_and(|other| other != run))
        .filter(|one| one.get("tree").and_then(Value::as_str).is_some_and(|other| other != tree))
        .filter(|one| one.get("at").and_then(Value::as_u64).is_none_or(|at| now.saturating_sub(at) <= INFER_MAX_AGE_MS))
        .any(|one| has_open_change_request(&one))
}

fn has_open_change_request(panel: &Value) -> bool {
    panel
        .get("reviewers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|tally| tally.get("findings").and_then(Value::as_array).into_iter().flatten())
        .any(|one| {
            one.get("outcome").and_then(Value::as_str) == Some("open")
                && one.get("severity").and_then(Value::as_str) == Some("change-requested")
        })
}

/// The text of a finding as its reviewer wrote it.
fn full_of<'a>(found: &'a Aggregate) -> impl Fn(&str, &str, &str, i64) -> Option<Full<'a>> {
    move |reviewer, severity, file, line| {
        found
            .results
            .iter()
            .rev()
            .filter(|one| one.name == reviewer)
            .flat_map(|one| one.findings.iter().rev())
            .find(|one| one.severity.name() == severity && one.file == file && i64::from(one.line) == line)
            .map(|one| Full {
                summary: &one.summary,
                detail: &one.detail,
                suggestion: &one.suggestion,
            })
    }
}

/// What the run records about the panel, decided before anything is written.
struct Recording<'a> {
    ws: &'a str,
    record: Value,
    /// The findings store's records of the panel.
    stored: Vec<Value>,
    /// The findings to fix for the progress bar; none when the panel left it as it was.
    fact: Option<u64>,
    /// Whether the repo records its panels.
    recorded: bool,
}

struct Panel<'a> {
    own: bool,
    plan_json: Option<&'a Value>,
    found: &'a Aggregate,
    plan: Option<&'a Plan>,
}

/// The records of a run in workspace `ws`. None: leave the whole command to TypeScript.
fn prepare<'a>(env: &Env, ws: &'a str, panel: &Panel<'_>, now: u64) -> Option<Recording<'a>> {
    let top = crate::git::run(&env.cwd, &["rev-parse", "--show-toplevel"]).unwrap_or_default();
    let recorded = if top.is_empty() { true } else { outcome::records(env, &top)? };
    let repo = if top.is_empty() { None } else { ob_cli::env::repo_of(&env.root, Path::new(&top)) };
    let tally = tally_values(panel.found, panel.plan);
    let record = review_record(
        panel.plan_json,
        &tally,
        &RecordMeta {
            own: panel.own,
            at: now,
            repo: repo.as_deref(),
            status: None,
        },
    );

    if recorded && !top.is_empty() && may_infer(&env.meta(), ws, &record, now) {
        return None;
    }
    let text = |key: &str| record.get(key).and_then(Value::as_str);
    let plan = |first: &str, second: &str| panel.plan_json.and_then(|raw| raw.get(first)).and_then(|one| one.get(second));
    let stored = panel_records(
        &tally,
        &full_of(panel.found),
        &PanelMeta {
            ws,
            repo: text("repo"),
            pr: plan("pr", "number").and_then(Value::as_u64),
            branch: plan("scope", "branch").and_then(Value::as_str),
            run: text("run"),
        },
        now,
    );

    if text("run").is_none() && panel.plan_json.and_then(|raw| raw.get("startedAt")).is_some() {
        return None;
    }

    // A cut through a surrogate pair gives U+FFFD here and a lone surrogate in TypeScript.
    if record.to_string().contains('\u{FFFD}') || stored.iter().any(|one| one.to_string().contains('\u{FFFD}')) {
        return None;
    }
    let ran = record.get("reviewers").and_then(Value::as_array).is_some_and(|list| !list.is_empty());

    Some(Recording {
        ws,
        fact: (panel.found.unparsed.is_empty() && ran).then(|| findings_to_fix(&record)),
        record,
        stored,
        recorded,
    })
}

impl Recording<'_> {
    /// The history and findings records, after the report is saved. A store that cannot be written loses the stats, never the review.
    fn save(self, env: &Env, io: &mut Io<'_>) {
        let meta = env.meta();

        if !append_history(&meta, self.ws, &self.record) {
            drop(writeln!(
                io.err,
                "overbridge review: could not record the panel in {}'s history; review stats will not count it",
                self.ws
            ));
        }
        if !append_findings(&meta, self.ws, self.stored) {
            drop(writeln!(io.err, "overbridge review: could not record the findings; findings stats will not count this panel"));
        }
    }
}

/// Everything `run` reads from the folder.
struct Folder {
    plan_json: Option<Value>,
    copilot: String,
    outputs: Vec<Output>,
}

fn read_folder(dir: &Path) -> Option<Folder> {
    let plan_text = read_text(&dir.join("plan.json"))?;
    let plan_json = if plan_text.is_empty() { None } else { Some(serde_json::from_str::<Value>(&plan_text).ok()?) };

    Some(Folder {
        plan_json,
        copilot: read_text(&dir.join("copilot.jsonl"))?,
        outputs: outputs(dir)?,
    })
}

pub(super) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(ask) = parse(args) else {
        return Exit::Fallback;
    };
    let dir = Path::new(ask.dir);
    let Some(folder) = read_folder(dir) else {
        return Exit::Fallback;
    };
    let Ok(plan) = folder.plan_json.as_ref().map(Plan::from_value).transpose() else {
        return Exit::Fallback;
    };
    let own = ask.own.or_else(|| plan.as_ref().and_then(|one| one.own)).unwrap_or(false);
    let Ok(found) = aggregate(&Input {
        outputs: &folder.outputs,
        copilot: &folder.copilot,
        plan: plan.as_ref(),
        own,
    }) else {
        return Exit::Fallback;
    };
    let value = to_value(&found, plan.as_ref(), ask.dir, own);
    let panel = Panel {
        own,
        plan_json: folder.plan_json.as_ref(),
        found: &found,
        plan: plan.as_ref(),
    };
    let ws = env.name.as_deref().filter(|name| !name.is_empty());
    let recording = match ws.map(|name| prepare(env, name, &panel, io.now_ms)) {
        Some(None) => return Exit::Fallback,
        Some(Some(recording)) => Some(recording),
        None => None,
    };

    if std::fs::write(dir.join("aggregate.json"), format!("{value}\n")).is_err() {
        return Exit::Fallback;
    }

    if let Some(recording) = &recording
        && let Some(count) = recording.fact
        && !facts::record_review(&env.meta(), recording.ws, count, io.now_ms)
    {
        return Exit::Fallback;
    }

    if let Some(recording) = recording.filter(|one| one.recorded) {
        recording.save(env, io);
    }

    print(io, &value.to_string())
}
