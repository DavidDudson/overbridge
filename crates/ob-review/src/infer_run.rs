//! `review aggregate`'s settling step: the earlier same-branch panel's undecided change requests are recorded as fixed if their lines changed in
//! between, else skipped.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::{Value, json};

use super::infer::{
    Current, INFER_MAX_AGE_MS, Pending, changed_ranges, infer_outcomes, pending_findings,
    previous_panel, still_open,
};
use super::writers::{append, append_history};
use crate::Io;
use ob_findings::safe_name;

/// The note an inferred disposition carries.
const INFERRED_NOTE: &str = "inferred: its lines changed before the next panel on this branch";

/// The panel and review-outcome records of `ws` at or after `since`, oldest first. Other kinds never reach the inference.
fn read_history(meta: &Path, ws: &str, since: u64) -> Vec<Value> {
    let Ok(bytes) = std::fs::read(
        meta.join("history")
            .join(format!("{}.jsonl", safe_name(ws))),
    ) else {
        return Vec::new();
    };

    String::from_utf8_lossy(&bytes)
        .split('\n')
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|record| {
            matches!(
                record.get("kind").and_then(Value::as_str),
                Some("review" | "review-outcome")
            )
        })
        .filter(|record| {
            record
                .get("at")
                .and_then(Value::as_u64)
                .is_some_and(|at| at >= since)
        })
        .collect()
}

fn failed(io: &mut Io<'_>, reason: &str) {
    drop(writeln!(
        io.err,
        "overbridge review: could not infer the previous panel's outcomes ({reason})"
    ));
}

/// Where and when a panel was aggregated.
pub(super) struct Scene<'a> {
    pub(super) meta: &'a Path,
    pub(super) ws: &'a str,
    /// The repo's top folder; empty outside a repo.
    pub(super) top: &'a str,
    /// The history record about to be written for the panel.
    pub(super) current: &'a Value,
    pub(super) now: u64,
}

/// An actioned disposition per fixed finding, naming the newest commit since the `previous` panel that touched its file.
fn inferred(
    scene: &Scene<'_>,
    previous: &Value,
    pending: &[Pending],
    fixed: &[String],
) -> Vec<Value> {
    let fixed_by = |id: &str| {
        let since = previous.get("head")?.as_str()?;
        let file = pending.iter().find(|one| one.id == id)?.file.as_str();
        let range = format!("{since}..{}", scene.current.get("head")?.as_str()?);

        ob_cmd::git::run(
            Path::new(scene.top),
            &[
                "log",
                "-1",
                "--no-merges",
                "--first-parent",
                "--format=%H",
                &range,
                "--",
                file,
            ],
        )
        .filter(|sha| !sha.is_empty())
    };

    fixed
        .iter()
        .map(|id| {
            let mut decision = json!({ "kind": "disposition", "at": scene.now, "ws": scene.ws, "id": id, "outcome": "actioned", "note": INFERRED_NOTE, "by": "review-inferred" });

            if let (Some(sha), Some(fields)) = (fixed_by(id), decision.as_object_mut()) {
                fields.insert("fixSha".to_owned(), json!(sha));
            }

            decision
        })
        .collect()
}

/// Records the earlier panel's outcomes. Writes nothing without a pending change request and a diff between the two trees; an unwritable store is
/// reported, never fatal.
pub(super) fn settle(scene: &Scene<'_>, io: &mut Io<'_>) {
    let Scene {
        meta,
        ws,
        top,
        current,
        now,
    } = *scene;
    let text = |key: &str| current.get(key).and_then(Value::as_str);
    let (Some(run), Some(tree)) = (text("run"), text("tree")) else {
        return;
    };

    if top.is_empty() {
        return;
    }
    let records = read_history(meta, ws, now.saturating_sub(INFER_MAX_AGE_MS));
    let Some(previous) = previous_panel(
        &records,
        &Current {
            run,
            tree,
            repo: text("repo"),
            branch: text("branch"),
        },
        now,
    ) else {
        return;
    };
    // a finding this panel still reports open is not resolved, whatever changed around it
    let open = still_open(previous, current);
    let pending: Vec<_> = pending_findings(previous, &records)
        .into_iter()
        .filter(|one| !open.contains(one.id.as_str()))
        .collect();
    let (Some(before_run), Some(before_tree)) = (
        previous
            .get("run")
            .and_then(Value::as_str)
            .filter(|found| !found.is_empty()),
        previous
            .get("tree")
            .and_then(Value::as_str)
            .filter(|found| !found.is_empty()),
    ) else {
        return;
    };

    if pending.is_empty() {
        return;
    }
    let diff = ob_cmd::git::run_out(
        Path::new(top),
        &[
            "diff",
            "--no-color",
            "--no-renames",
            "-U0",
            before_tree,
            tree,
        ],
    );

    if !diff.ok {
        return;
    }
    let (fixed, skipped) = infer_outcomes(&pending, &changed_ranges(&diff.stdout));
    let known: BTreeSet<&str> = pending.iter().map(|one| one.id.as_str()).collect();
    let outcomes: Vec<Value> = fixed
        .iter()
        .map(|id| json!({ "id": id, "outcome": "fixed" }))
        .chain(
            skipped
                .iter()
                .map(|id| json!({ "id": id, "outcome": "skipped" })),
        )
        .filter(|one| {
            one.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| known.contains(id))
        })
        .collect();
    // dispositions first: the history outcome is what marks a finding decided, so a failed write here leaves it pending for the next panel
    let dispositions = inferred(scene, previous, &pending, &fixed);
    if !append(&meta.join("findings"), ws, &dispositions) {
        return failed(io, "the findings store cannot be written");
    }

    if !append_history(
        meta,
        ws,
        &json!({ "kind": "review-outcome", "at": now, "run": before_run, "outcomes": outcomes, "inferred": true }),
    ) {
        failed(io, "the history cannot be written");
    }
}
