//! `overbridge review hold <dir> [--summary <text>]`: keep the panel's aggregated findings for the user to
//! post, and mark the review environment ready. Posts nothing.
//!
//! An incomplete finding, unknown tier, non-whole line number or any other failure answers `Exit::Fallback`.

use std::convert::Infallible;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use ob_env::Env;
use ob_fs::{LockPolicy, StateLock, SystemPace, update_json};
use serde_json::{Value, json};

use super::{NOTES, fail, print, progress, review_of, usage};
use ob_cmd::{Exit, Io};
use ob_findings::held::{
    Change, Check, Finding, Held, Severity, changes_of, checks_of, write_held,
};
use ob_findings::proof;

pub(super) fn lock(meta: &Path) -> Option<StateLock> {
    StateLock::acquire(
        &meta.join("review-held.lock"),
        LockPolicy::default(),
        &SystemPace,
    )
    .ok()
}

/// The `<dir>` and `--summary` of the command line. None for any other flag, a `--summary` with no value, or not exactly one folder.
fn parse<'a>(args: &[&'a str]) -> Option<(&'a str, &'a str)> {
    let mut summary = "";
    let mut dirs = Vec::new();
    let mut rest = args.iter().copied();

    while let Some(arg) = rest.next() {
        match arg {
            "--summary" => summary = rest.next().filter(|value| !value.starts_with('-'))?,
            inline if inline.starts_with("--summary=") => {
                summary = inline.strip_prefix("--summary=")?;
            }
            flag if flag.starts_with('-') => return None,
            word => dirs.push(word),
        }
    }

    match dirs.as_slice() {
        [dir] => Some((dir, summary)),
        _ => None,
    }
}

fn text_of<'a>(entry: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    entry.get(key)?.as_str()
}

/// The finding at `index` of the aggregate: every field present, a known tier, a whole line number.
fn finding_of(index: usize, entry: &Value) -> Option<Finding> {
    let entry = entry.as_object()?;
    let severity = Severity::from_name(text_of(entry, "severity")?)?;

    Some(Finding {
        id: i64::try_from(index).ok()?,
        severity,
        persona: text_of(entry, "persona")?.to_owned(),
        file: text_of(entry, "file")?.to_owned(),
        line: entry.get("line")?.as_i64()?,
        summary: text_of(entry, "summary")?.to_owned(),
        detail: std::iter::once(text_of(entry, "detail")?.to_owned())
            .chain(proof::line(
                entry.get("bug").and_then(Value::as_bool),
                text_of(entry, "category").unwrap_or_default(),
                text_of(entry, "proof").unwrap_or_default(),
            ))
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        suggestion: text_of(entry, "suggestion")?.to_owned(),
        keep: severity != Severity::Future,
    })
}

/// The findings of `<dir>/aggregate.json`, in order.
fn aggregated(dir: &Path) -> Option<Vec<Finding>> {
    let raw = std::fs::read_to_string(dir.join("aggregate.json")).ok()?;
    let aggregate: Value = serde_json::from_str(&raw).ok()?;

    aggregate
        .get("findings")?
        .as_array()?
        .iter()
        .enumerate()
        .map(|(index, entry)| finding_of(index, entry))
        .collect()
}

/// What the agent wrote beside its findings.
#[derive(Default)]
struct Notes {
    does: String,
    checked: Vec<Check>,
    skim: String,
    changes: Vec<Change>,
}

fn noted(dir: &Path) -> Option<Notes> {
    let raw = match std::fs::read_to_string(dir.join(NOTES)) {
        Ok(raw) => raw,
        Err(why) if why.kind() == ErrorKind::NotFound => {
            return Some(Notes::default());
        }
        Err(_) => return None,
    };
    let notes: Value = serde_json::from_str(&raw).ok()?;
    let notes = notes.as_object()?;
    let skim = text_of(notes, "skim").unwrap_or_default().to_owned();

    let does = text_of(notes, "does").unwrap_or_default().to_owned();

    Some(Notes {
        does,
        checked: checks_of(notes),
        skim,
        changes: changes_of(notes),
    })
}

/// Set the review environment's `status` to ready and its `head` to the commit held for, under the state lock.
fn mark_ready(meta: &Path, ws: &str, head: &str) -> bool {
    update_json(
        &meta.join("state.json"),
        (&meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        || json!({"version": 1, "workspaces": {}}),
        |state: &mut Value| -> Result<(), Infallible> {
            let review = state
                .get_mut("workspaces")
                .and_then(|all| all.get_mut(ws))
                .and_then(|found| found.get_mut("review"))
                .and_then(Value::as_object_mut);

            if let Some(review) = review {
                review.insert("status".to_owned(), json!("ready"));
                review.insert("head".to_owned(), json!(head));
            }

            Ok(())
        },
    )
    .is_ok()
}

/// The commit checked out in the repository worktree that holds `cwd`.
pub(super) fn head_of(cwd: &Path) -> Option<String> {
    let top =
        ob_cmd::git::run(cwd, &["rev-parse", "--show-toplevel"]).filter(|dir| !dir.is_empty())?;

    ob_cmd::git::run(&PathBuf::from(top), &["rev-parse", "HEAD"]).filter(|head| !head.is_empty())
}

pub(super) fn run(
    env: &Env,
    args: &[&str],
    io: &mut Io<'_>,
    head_of: &dyn Fn(&Path) -> Option<String>,
) -> Exit {
    let Some((dir, summary)) = parse(args) else {
        return usage(io);
    };
    let reviewed = env
        .name
        .as_deref()
        .map(|name| review_of(env, name).map(|found| found.map(|found| (name, found))))
        .transpose();
    let (ws, (slug, pr)) = match reviewed.map(Option::flatten) {
        Ok(Some(found)) => found,
        Ok(None) => {
            return fail(
                io,
                "review hold runs in a review environment (a workspace the review tick opened)",
            );
        }
        Err(fault) => return fail(io, &fault.to_string()),
    };
    let Some(findings) = aggregated(Path::new(dir)) else {
        return fail(
            io,
            &format!(
                "{dir}/aggregate.json cannot be read. Run overbridge review aggregate {dir} first"
            ),
        );
    };
    let Some(Notes {
        does,
        checked,
        skim,
        changes,
    }) = noted(Path::new(dir))
    else {
        return fail(io, &format!("{dir}/{NOTES} is not a JSON object"));
    };
    let Some(head) = head_of(&env.cwd) else {
        return fail(io, "could not read the PR head: git rev-parse failed");
    };
    let meta = env.meta();
    let count = findings.len();
    let feedback = Held {
        slug: slug.clone(),
        pr,
        head: head.clone(),
        at: ob_time::iso_text(io.now_ms),
        summary: summary.to_owned(),
        does,
        checked,
        skim,
        changes,
        findings,
    };

    let written = lock(&meta).is_some_and(|_held| write_held(&meta, ws, &feedback));
    if !written || !mark_ready(&meta, ws, &head) {
        return fail(io, &format!("could not hold the feedback for {ws}"));
    }
    drop(std::fs::remove_file(progress::path(&meta, ws)));

    print(
        io,
        &format!("held {count} finding(s) for {slug}#{pr}. Nothing was posted"),
    )
}
