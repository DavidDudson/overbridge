//! `overbridge review aggregate <dir> [--own | --theirs]`: merges the persona outputs in `dir`, saves `aggregate.json` and records the panel in the
//! workspace's history, findings store and progress facts.
//!
//! Anything but a plain run is `overbridge: <message>` and exit 1, decided before writing where possible: another flag, an unreadable plan or
//! output, a config that does not load or an unwritable store. A follow-up panel on the branch also settles the earlier one's undecided change
//! requests.

use std::path::Path;
use std::time::UNIX_EPOCH;

use ob_env::Env;
use serde_json::Value;

use super::aggregate::{Aggregate, Input, Output, Plan, aggregate};
use super::aggregate_out::{tally_values, to_value};
use super::reviewers::{CommentReviewer, Reviewers};
use super::writers::{
    Full, PanelMeta, RecordMeta, append_findings, append_history, finding_id, findings_to_fix,
    panel_records, review_record,
};
use super::{NOTES, facts, fail, infer_run, outcome, print, usage};
use ob_cmd::{Exit, Io};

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
            own: if own {
                Some(true)
            } else {
                theirs.then_some(false)
            },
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
    let since = std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?;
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

    names.retain(|name| {
        name.strip_suffix(".json").is_some()
            && name != "plan.json"
            && name != "aggregate.json"
            && name != NOTES
    });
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

/// The text of a finding as its reviewer wrote it.
pub(super) fn full_of<'a>(
    found: &'a Aggregate,
) -> impl Fn(&str, &str, &str, i64, &str) -> Option<Full<'a>> {
    move |reviewer, severity, file, line, id| {
        found
            .results
            .iter()
            .rev()
            .filter(|one| one.name == reviewer)
            .flat_map(|one| one.findings.iter().rev())
            .find(|one| {
                one.severity.name() == severity
                    && one.file == file
                    && i64::from(one.line) == line
                    && finding_id(reviewer, severity, file, line, &one.summary) == id
            })
            .map(|one| {
                let said = found
                    .kept
                    .iter()
                    .find(|kept| {
                        kept.persona == reviewer
                            && kept.finding.file == one.file
                            && kept.finding.line == one.line
                            && kept.finding.summary == one.summary
                    })
                    .map_or(one, |kept| &kept.finding);

                Full {
                    summary: &one.summary,
                    detail: &one.detail,
                    suggestion: &one.suggestion,
                    bug: said.bug,
                    proof: &said.proof,
                }
            })
    }
}

/// What the run records about the panel, decided before anything is written.
struct Recording<'a> {
    ws: &'a str,
    /// The repo's top folder; empty outside a repo.
    top: String,
    record: Value,
    /// The findings store's records of the panel.
    stored: Vec<Value>,
    /// The findings to fix for the progress bar; none when the panel left it as it was.
    fact: Option<u64>,
    /// Whether the repo records its panels.
    recorded: bool,
}

struct Panel<'a> {
    reviewers: Reviewers,
    own: bool,
    plan_json: Option<&'a Value>,
    found: &'a Aggregate,
    plan: Option<&'a Plan>,
}

/// The records of a run in workspace `ws`. None when the config does not load or a record holds U+FFFD.
fn prepare<'a>(env: &Env, ws: &'a str, panel: &Panel<'_>, now: u64) -> Option<Recording<'a>> {
    let top = ob_cmd::git::run(&env.cwd, &["rev-parse", "--show-toplevel"]).unwrap_or_default();
    let recorded = if top.is_empty() {
        true
    } else {
        outcome::records(env, &top)?
    };
    let repo = if top.is_empty() {
        None
    } else {
        ob_env::env::repo_of(&env.root, Path::new(&top))
    };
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

    let text = |key: &str| record.get(key).and_then(Value::as_str);
    let plan = |first: &str, second: &str| {
        panel
            .plan_json
            .and_then(|raw| raw.get(first))
            .and_then(|one| one.get(second))
    };
    let stored = panel_records(
        &tally,
        &full_of(panel.found),
        &PanelMeta {
            reviewers: panel.reviewers,
            ws,
            repo: text("repo"),
            pr: plan("pr", "number").and_then(Value::as_u64),
            branch: plan("scope", "branch").and_then(Value::as_str),
            run: text("run"),
            sha: plan("scope", "head").and_then(Value::as_str),
        },
        now,
    );

    if text("run").is_none()
        && panel
            .plan_json
            .and_then(|raw| raw.get("startedAt"))
            .is_some()
    {
        return None;
    }

    // U+FFFD can mark a cut through a surrogate pair: refuse to store it
    if record.to_string().contains('\u{FFFD}')
        || stored
            .iter()
            .any(|one| one.to_string().contains('\u{FFFD}'))
    {
        return None;
    }
    let ran = record
        .get("reviewers")
        .and_then(Value::as_array)
        .is_some_and(|list| !list.is_empty());

    Some(Recording {
        ws,
        top,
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

        infer_run::settle(
            &infer_run::Scene {
                meta: &meta,
                ws: self.ws,
                top: &self.top,
                current: &self.record,
                now: io.now_ms,
            },
            io,
        );

        keep_outcome(&meta, self.ws, (&self.record, &self.stored), io.now_ms);
        if !append_history(&meta, self.ws, &self.record) {
            drop(writeln!(
                io.err,
                "overbridge review: could not record the panel in {}'s history. Review stats will not count it",
                self.ws
            ));
        }
        if !append_findings(&meta, self.ws, self.stored) {
            drop(writeln!(
                io.err,
                "overbridge review: could not record the findings. Findings stats will not count this panel"
            ));
        }
    }
}

/// The panel's reviewers and findings, for the workspace's outcome record. Best effort.
fn keep_outcome(meta: &Path, ws: &str, (record, stored): (&Value, &[Value]), now: u64) {
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let Some(repo) = text(record, "repo") else {
        return;
    };
    let personas = record
        .get("reviewers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|one| text(one, "status").as_deref() != Some("skipped"))
        .filter_map(|one| text(one, "name"));
    let findings = stored
        .iter()
        .filter(|one| text(one, "kind").as_deref() == Some("finding"))
        .filter_map(|one| {
            let line = one
                .get("line")
                .and_then(Value::as_u64)
                .filter(|line| *line > 0);

            Some(ob_fs::outcome::Finding {
                id: text(one, "id")?,
                severity: text(one, "severity")?,
                disposition: ob_fs::outcome::Disposition::Open,
                reason: None,
                summary: text(one, "summary"),
                location: text(one, "file").map(|file| match line {
                    Some(line) => format!("{file}:{line}"),
                    None => file,
                }),
                at: None,
                by: None,
            })
        });

    drop(ob_fs::outcome::update(meta, ws, &repo, now, |layer| {
        layer.review.get_or_insert_default().add(personas, findings);
    }));
}

/// Everything `run` reads from the folder.
struct Folder {
    plan_json: Option<Value>,
    comments: Vec<(CommentReviewer, String)>,
    outputs: Vec<Output>,
}

fn read_folder(dir: &Path, reviewers: &[CommentReviewer]) -> Option<Folder> {
    let plan_text = read_text(&dir.join("plan.json"))?;
    let plan_json = if plan_text.is_empty() {
        None
    } else {
        Some(serde_json::from_str::<Value>(&plan_text).ok()?)
    };

    Some(Folder {
        plan_json,
        comments: reviewers
            .iter()
            .map(|one| Some((*one, read_text(&dir.join(format!("{}.jsonl", one.id)))?)))
            .collect::<Option<_>>()?,
        outputs: outputs(dir)?,
    })
}

pub(super) fn run(env: &Env, reviewers: Reviewers, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(ask) = parse(args) else {
        return usage(io);
    };
    let dir = Path::new(ask.dir);
    let Some(folder) = read_folder(dir, reviewers.comments) else {
        let files = reviewers
            .comments
            .iter()
            .map(|one| format!(", {}.jsonl", one.id))
            .collect::<Vec<_>>()
            .concat();

        return fail(
            io,
            &format!(
                "{} has an unreadable plan.json{files} or reviewer output",
                ask.dir
            ),
        );
    };
    let parsed = folder
        .plan_json
        .as_ref()
        .map(|raw| Plan::from_value(raw, reviewers.local));
    let Ok(plan) = parsed.transpose() else {
        return fail(io, &format!("{}/plan.json is not a plan", ask.dir));
    };
    let own = ask
        .own
        .or_else(|| plan.as_ref().and_then(|one| one.own))
        .unwrap_or(false);
    let Ok(found) = aggregate(&Input {
        outputs: &folder.outputs,
        comments: &folder.comments,
        local: reviewers.local,
        plan: plan.as_ref(),
        own,
    }) else {
        return fail(
            io,
            &format!("a reviewer output in {} is not a result", ask.dir),
        );
    };
    let value = to_value(&found, plan.as_ref(), ask.dir, own);
    let panel = Panel {
        reviewers,
        own,
        plan_json: folder.plan_json.as_ref(),
        found: &found,
        plan: plan.as_ref(),
    };
    let ws = env.name.as_deref().filter(|name| !name.is_empty());
    let recording = match ws.map(|name| prepare(env, name, &panel, io.now_ms)) {
        Some(None) => {
            return fail(
                io,
                "could not prepare the panel's records: the repo's config does not load",
            );
        }
        Some(Some(recording)) => Some(recording),
        None => None,
    };

    if std::fs::write(dir.join("aggregate.json"), format!("{value}\n")).is_err() {
        return fail(io, &format!("could not write {}/aggregate.json", ask.dir));
    }

    if let Some(recording) = &recording
        && let Some(count) = recording.fact
        && !facts::record_review(&env.meta(), recording.ws, count, io.now_ms)
    {
        return fail(
            io,
            "could not record the panel in the workspace's progress facts",
        );
    }

    if let Some(recording) = recording.filter(|one| one.recorded) {
        recording.save(env, io);
    }

    print(io, &value.to_string())
}
