//! `overbridge review outcome <dir> [--fixed ids] [--skipped ids] [--confirmed ids] [--contradicted ids] [--notes json]`:
//! record what became of the panel's findings.
//!
//! Appends a `review-outcome` record to the workspace's history, a disposition per fixed or skipped finding
//! to its findings file, and adds both sets of findings to the progress facts.
//!
//! Anything but a plain run (another flag, no workspace, a missing or odd plan or aggregate, an unreported
//! id, no ids, an unloadable config, an unwritable store) is `overbridge: <message>` and exit 1, before
//! anything is written where possible.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

use ob_env::Env;
use ob_fs::outcome::Disposition;
use serde_json::{Value, json};

use super::writers::{self, append, cut_history, safe_name};
use super::{facts, fail, print, usage};
use ob_cmd::{Exit, Io};

/// The note a fixed finding's disposition carries when `--notes` names none; from the next major every one is named.
const FIXED_NOTE: &str = "fixed in the mob-review apply step";

/// The note a skipped finding's disposition carries.
const SKIPPED_NOTE: &str = "left unfixed in the mob-review apply step";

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
    /// `--notes`: a JSON object of how each fixed id was fixed.
    notes: Option<&'a str>,
}

/// The folder, the four id lists and the notes. None for any other flag, a flag with no value, or not exactly one
/// folder.
fn parse<'a>(args: &[&'a str]) -> Option<Ask<'a>> {
    let mut dirs = Vec::new();
    let mut sets = vec![Vec::new(); OUTCOMES.len()];
    let mut rest = args.iter().copied();
    let mut notes = None;

    while let Some(arg) = rest.next() {
        let named = OUTCOMES.iter().position(|(flag, _)| {
            arg == *flag
                || arg
                    .strip_prefix(flag)
                    .is_some_and(|tail| tail.starts_with('='))
        });

        if let Some(tail) = arg.strip_prefix("--notes") {
            notes = Some(match tail.strip_prefix('=') {
                Some(value) => value,
                None if tail.is_empty() => rest.next().filter(|text| !text.starts_with('-'))?,
                None => return None,
            });
        } else if let Some(slot) = named {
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
        [dir] => Some(Ask { dir, sets, notes }),
        _ => None,
    }
}

/// How each of the `fixed` findings was fixed, one checked line per id. With `every`, a fixed id with none is
/// refused.
pub(super) fn fix_notes(
    given: Option<&str>,
    fixed: &[&str],
    every: bool,
) -> Result<BTreeMap<String, String>, String> {
    let named: BTreeMap<String, String> = given
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_parse| r#"--notes is a JSON object such as {"a1b2c3d4":"how it was fixed"}"#)?
        .unwrap_or_default();

    if let Some(id) = named.keys().find(|id| !fixed.contains(&id.as_str())) {
        return Err(format!("--notes names {id}, which is not in --fixed"));
    }
    let missing: Vec<&str> = fixed
        .iter()
        .copied()
        .filter(|id| !named.contains_key(*id))
        .collect();

    if every && !missing.is_empty() {
        return Err(format!(
            "say how each fixed finding was fixed: --notes has none for {}",
            missing.join(", ")
        ));
    }

    named
        .into_iter()
        .map(|(id, note)| {
            let note = ob_findings::fix_note(&id, &note).map_err(|fault| fault.to_string())?;

            Ok((id, note))
        })
        .collect()
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Each finding's newest decision in `file` taken in `span`: true when it was actioned.
fn newest_decisions(file: &Path, span: Range<f64>) -> BTreeMap<String, bool> {
    ob_fs::read::<Value>(file).map_or_default(|lines| {
        lines
            .filter(|line| line.get("kind").and_then(Value::as_str) == Some("disposition"))
            .filter(|line| span.contains(&line.get("at").and_then(Value::as_f64).unwrap_or(0.0)))
            .filter_map(|line| {
                let actioned = line.get("outcome").and_then(Value::as_str) == Some("actioned");

                Some((line.get("id")?.as_str()?.to_owned(), actioned))
            })
            .collect()
    })
}

/// The file the decisions on `ws`'s findings are kept in.
#[must_use]
pub fn decisions_file(meta: &Path, ws: &str) -> PathBuf {
    writers::file_of(&meta.join("findings"), ws)
}

/// The decisions on `ws`'s findings made in `span`, by finding id: true when fixed. The span ends where
/// the next panel starts, whose findings can carry the same ids.
#[must_use]
pub fn decided(meta: &Path, ws: &str, span: Range<f64>) -> BTreeMap<String, bool> {
    newest_decisions(&decisions_file(meta, ws), span)
}

/// The ids whose newest decision in `file` is not-actioned: the default for a skipped id never replaces
/// a decision the user or an earlier step already made.
fn declined(file: &Path) -> BTreeSet<String> {
    newest_decisions(file, 0.0..f64::INFINITY)
        .into_iter()
        .filter_map(|(id, actioned)| (!actioned).then_some(id))
        .collect()
}

/// The ids whose newest decision in `file` is the user's, which the review never replaces.
fn by_user(file: &Path) -> BTreeSet<String> {
    ob_fs::read::<Value>(file)
        .map_or_default(|lines| {
            lines
                .filter(|line| line.get("kind").and_then(Value::as_str) == Some("disposition"))
                .filter_map(|line| {
                    let user = line.get("by").and_then(Value::as_str) == Some("user");
                    let at = line.get("at").and_then(Value::as_u64).unwrap_or_default();

                    Some((line.get("id")?.as_str()?.to_owned(), (at, user)))
                })
                .fold(BTreeMap::new(), |mut newest, (id, (at, user))| {
                    let held = newest.entry(id).or_insert((at, user));

                    if at >= held.0 {
                        *held = (at, user);
                    }
                    newest
                })
        })
        .into_iter()
        .filter_map(|(id, (_, user))| user.then_some(id))
        .collect()
}

/// `runId` of the saved plan.
fn run_id(plan: &Value) -> Option<String> {
    let started = plan
        .get("startedAt")?
        .as_u64()
        .filter(|at| *at < (1 << 53))?;
    let named = |key: &str| {
        plan.get("scope")
            .and_then(|found| found.get(key))
            .and_then(Value::as_str)
    };

    writers::run_id(started, named("branch"), named("head"))
}

/// Whether the repo at `top` records its panels (`review.record`, true unless its config says no). None when the config does not load.
pub(super) fn records(env: &Env, top: &str) -> Option<bool> {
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

/// Add the `--fixed` and `--skipped` ids to the progress facts. A future finding is not counted as one to fix, so
/// settling it settles nothing.
fn settle_facts(meta: &Path, ws: &str, aggregate: &Value, sets: &[Vec<&str>]) -> bool {
    let future: BTreeSet<&str> = aggregate
        .get("findings")
        .and_then(Value::as_array)
        .map_or_default(|found| {
            found
                .iter()
                .filter(|one| one.get("severity").and_then(Value::as_str) == Some("future"))
                .filter_map(|one| one.get("id")?.as_str())
                .collect()
        });
    let counted = |slot: usize| -> BTreeSet<&str> {
        sets.get(slot)
            .into_iter()
            .flatten()
            .copied()
            .filter(|id| !future.contains(id))
            .collect()
    };

    facts::record_settled(meta, ws, &counted(0), &counted(1))
}

/// Record the findings' dispositions in the findings store and the workspace's outcome record.
fn record_decisions(
    meta: &Path,
    ws: &str,
    heads: Option<(&str, &str)>,
    io: &mut Io<'_>,
    (fixed, skipped, notes): (&[&str], &[&str], &BTreeMap<String, String>),
) {
    let store = meta.join("findings");
    let file = writers::file_of(&store, ws);
    let user_decided = by_user(&file);
    let kept: BTreeSet<String> = declined(&file).union(&user_decided).cloned().collect();
    let fixed: Vec<&str> = fixed
        .iter()
        .copied()
        .filter(|id| !user_decided.contains(*id))
        .collect();
    let actioned = fixed.iter().map(|id| {
        let note = notes.get(*id).map_or(FIXED_NOTE, String::as_str);

        json!({ "kind": "disposition", "at": io.now_ms, "ws": ws, "id": id, "outcome": "actioned", "note": note, "by": "review-outcome" })
    });
    let left = skipped
        .iter()
        .filter(|id| !kept.contains(**id) && !fixed.contains(id))
        .map(|id| {
            json!({ "kind": "disposition", "at": io.now_ms, "ws": ws, "id": id, "outcome": "not-actioned", "reason": "left-unfixed", "note": SKIPPED_NOTE, "by": "review-outcome" })
        });
    let dispositions: Vec<Value> = actioned.chain(left).collect();

    let stored = append(&store, ws, &dispositions)
        && heads.is_none_or(|(reviewed, head)| {
            let ids = fixed.iter().copied().collect();

            writers::stamp_fixes(meta, ws, &ids, (reviewed, head), io.now_ms)
        });

    if !stored {
        drop(writeln!(
            io.err,
            "overbridge review: could not record the finding decisions"
        ));
    }

    let became: Vec<_> = fixed
        .iter()
        .map(|id| (*id, Disposition::Fixed, notes.get(*id).map(String::as_str)))
        .chain(
            skipped
                .iter()
                .filter(|id| !kept.contains(**id) && !fixed.contains(id))
                .map(|id| (*id, Disposition::Open, Some("left-unfixed"))),
        )
        .collect();

    drop(ob_fs::outcome::dispose(
        meta,
        ws,
        io.now_ms,
        ob_fs::outcome::Decider::Agent,
        &became,
    ));
}

pub(super) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(ask) = parse(args) else {
        return usage(io);
    };
    let Some(ws) = env.name.as_deref().filter(|name| !name.is_empty()) else {
        return fail(io, "review outcome runs in a workspace");
    };
    let dir = Path::new(ask.dir);
    let (Some(plan), Some(aggregate)) = (
        read_json(&dir.join("plan.json")),
        read_json(&dir.join("aggregate.json")),
    ) else {
        return fail(
            io,
            &format!(
                "{0}/plan.json and {0}/aggregate.json must both be readable JSON: run overbridge review plan and aggregate first",
                ask.dir
            ),
        );
    };
    let Some(run) = run_id(&plan) else {
        return fail(io, &format!("{}/plan.json has no run id", ask.dir));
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
                return fail(io, &format!("no finding {id} in this panel"));
            }
            outcomes.push(json!({ "id": id, "outcome": outcome }));
        }
    }

    if outcomes.is_empty() {
        return usage(io);
    }
    let top = ob_cmd::git::run(&env.cwd, &["rev-parse", "--show-toplevel"]).unwrap_or_default();
    let record = if top.is_empty() {
        Some(true)
    } else {
        records(env, &top)
    };
    let Some(record) = record else {
        return fail(io, "the repo's config does not load");
    };
    let fixed = ask.sets.first().map_or_default(Vec::as_slice);
    let skipped = ask.sets.get(1).map_or_default(Vec::as_slice);
    let notes = match fix_notes(ask.notes, fixed, ob_proc::next_major()) {
        Ok(notes) => notes,
        Err(why) => return fail(io, &why),
    };
    let meta = env.meta();
    if !settle_facts(&meta, ws, &aggregate, &ask.sets) {
        return fail(
            io,
            &format!("could not record the outcomes of {ws}'s findings"),
        );
    }

    if record {
        let entry =
            json!({ "kind": "review-outcome", "at": io.now_ms, "run": run, "outcomes": outcomes });

        if !append(&meta.join("history"), ws, &[entry]) {
            return fail(
                io,
                &format!("could not record the outcomes in {ws}'s history"),
            );
        }
        cut_history(
            &meta
                .join("history")
                .join(format!("{}.jsonl", safe_name(ws))),
        );
    }
    let head = ob_cmd::git::run(&env.cwd, &["rev-parse", "HEAD"]).filter(|sha| !sha.is_empty());
    let reviewed = plan
        .get("scope")
        .and_then(|scope| scope.get("head"))
        .and_then(Value::as_str);
    record_decisions(
        &meta,
        ws,
        reviewed.zip(head.as_deref()),
        io,
        (fixed, skipped, &notes),
    );

    print(io, &format!("recorded {} outcome(s)", outcomes.len()))
}
