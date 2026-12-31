//! `review aggregate`'s printed and saved output: findings with ids, coverage table, notes, per-reviewer tally, summary.

use ob_findings::proof;
use ob_termtext::{cell, pad_start, text_width};
use serde_json::{Map, Number, Value, json};

use super::aggregate::{
    Aggregate, CODE_REVIEW, Finding, LINE_WINDOW, Persona, Plan, Severity, name_of,
};
use super::writers::{REASON_MAX_CHARS, finding_id, redact_summary};

/// Findings the summary lists; the rest are counted.
const SUMMARY_TOP: usize = 12;

const SEVERITIES: [Severity; 3] = [Severity::ChangeRequested, Severity::Nit, Severity::Future];

/// A number as JavaScript prints it: a whole value without a fraction.
pub(super) fn js_number(value: f64) -> Value {
    if value.fract() == 0.0
        && value.abs() < 9e18
        && let Ok(whole) = format!("{value}").parse::<i64>()
    {
        return json!(whole);
    }

    Number::from_f64(value).map_or(Value::Null, Value::Number)
}

fn count_of(findings: impl Iterator<Item = Severity>) -> [u64; 3] {
    findings.fold([0_u64; 3], |mut counts, severity| {
        let at = SEVERITIES
            .iter()
            .position(|known| *known == severity)
            .unwrap_or(0);

        if let Some(slot) = counts.get_mut(at) {
            *slot = slot.saturating_add(1);
        }

        counts
    })
}

fn counts_json(counts: [u64; 3]) -> Value {
    json!({ "changeRequested": counts[0], "nit": counts[1], "future": counts[2] })
}

/// One reviewer's counts before and after the filters.
pub(super) struct Tally {
    name: String,
    in_scope: bool,
    found: [u64; 3],
    kept: [u64; 3],
    status: String,
    reason: Option<String>,
    ms: Option<f64>,
    ms_first: bool,
    span: Option<(f64, f64)>,
    effort: Option<String>,
    findings: Vec<Value>,
}

impl Tally {
    pub(super) fn to_value(&self) -> Value {
        let mut out = Map::new();
        let timing = |out: &mut Map<String, Value>| {
            if let Some((start, end)) = self.span {
                out.insert("startedAt".to_owned(), js_number(start));
                out.insert("endedAt".to_owned(), js_number(end));
            }
        };

        out.insert("name".to_owned(), json!(self.name));
        out.insert("inScope".to_owned(), json!(self.in_scope));
        out.insert("found".to_owned(), counts_json(self.found));
        out.insert("kept".to_owned(), counts_json(self.kept));
        out.insert("status".to_owned(), json!(self.status));

        if let Some(reason) = &self.reason {
            out.insert("reason".to_owned(), json!(reason));
        }

        if self.ms_first
            && let Some(ms) = self.ms
        {
            out.insert("ms".to_owned(), js_number(ms));
        }
        timing(&mut out);

        if !self.ms_first
            && let Some(ms) = self.ms
        {
            out.insert("ms".to_owned(), js_number(ms));
        }

        if let Some(effort) = &self.effort {
            out.insert("effort".to_owned(), json!(effort));
        }

        if !self.findings.is_empty() {
            out.insert("findings".to_owned(), Value::Array(self.findings.clone()));
        }

        Value::Object(out)
    }
}

fn effort_of(plan: Option<&Plan>) -> String {
    plan.and_then(|found| found.effort.clone())
        .unwrap_or_else(|| "medium".to_owned())
}

/// A reason fit to keep in history: the first line, secrets blanked, capped.
fn brief(reason: &str) -> String {
    redact_summary(reason.lines().next().unwrap_or_default())
        .chars()
        .take(REASON_MAX_CHARS)
        .collect()
}

/// Why `name`'s output file did not parse, when it left one.
fn unparsed_why<'a>(name: &str, unparsed: &'a [(String, String)]) -> Option<&'a str> {
    unparsed
        .iter()
        .find(|(file, _)| name_of(file.strip_suffix(".json").unwrap_or(file)) == name)
        .map(|(_, why)| why.as_str())
}

fn tally_of(result: &Persona, found: &Aggregate, plan: Option<&Plan>) -> Tally {
    let ended = found
        .ended_at
        .iter()
        .find(|(name, _)| *name == result.name)
        .map(|(_, at)| *at);
    let started = plan.and_then(|one| one.started_at);
    let span = started.zip(ended).filter(|(start, end)| end >= start);

    let status = result
        .status
        .clone()
        .unwrap_or_else(|| if result.in_scope { "ok" } else { "skipped" }.to_owned());
    let reason = result
        .reason
        .as_deref()
        .map(brief)
        .or_else(|| (status != "ok").then(|| "no reason given".to_owned()));

    Tally {
        name: result.name.clone(),
        in_scope: result.in_scope,
        found: count_of(result.findings.iter().map(|finding| finding.severity)),
        kept: count_of(
            found
                .kept
                .iter()
                .filter(|one| one.persona == result.name)
                .map(|one| one.finding.severity),
        ),
        status,
        reason,
        ms: span.map(|(start, end)| end - start).or(result.ms),
        ms_first: result.ms.is_some(),
        span,
        effort: (result.name == CODE_REVIEW).then(|| effort_of(plan)),
        findings: found
            .records
            .iter()
            .filter(|(name, _)| *name == result.name)
            .map(|(_, record)| record.clone())
            .collect(),
    }
}

/// The reviewers the plan chose that left no usable result: they ran and failed.
fn missing(found: &Aggregate, plan: Option<&Plan>) -> Vec<Tally> {
    let Some(plan) = plan else {
        return Vec::new();
    };

    plan.personas
        .iter()
        .map(String::as_str)
        .chain((plan.code_review != Some(false)).then_some(CODE_REVIEW))
        .chain(plan.local.iter().copied())
        .filter(|name| !found.results.iter().any(|one| one.name == *name))
        .map(|name| Tally {
            name: name.to_owned(),
            in_scope: true,
            found: [0; 3],
            kept: [0; 3],
            status: "failed".to_owned(),
            reason: Some(unparsed_why(name, &found.unparsed).map_or_else(
                || "no result file".to_owned(),
                |why| brief(&format!("unparsed: {why}")),
            )),
            ms: None,
            ms_first: false,
            span: None,
            effort: (name == CODE_REVIEW).then(|| effort_of(Some(plan))),
            findings: Vec::new(),
        })
        .collect()
}

pub(super) fn tallies(found: &Aggregate, plan: Option<&Plan>) -> Vec<Tally> {
    found
        .results
        .iter()
        .map(|result| tally_of(result, found, plan))
        .chain(missing(found, plan))
        .collect()
}

fn total(counts: &[(String, u64)]) -> u64 {
    counts
        .iter()
        .fold(0_u64, |sum, (_, count)| sum.saturating_add(*count))
}

fn by_persona(counts: &[(String, u64)]) -> String {
    counts
        .iter()
        .map(|(name, count)| format!("{name}: {count}"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn notes(found: &Aggregate) -> Vec<String> {
    let dropped = &found.dropped;
    let mut out = Vec::new();
    let style = total(&dropped.style);

    out.extend(dropped.comments.iter().filter_map(|(reviewer, counts)| {
        let count = total(counts);

        (count > 0).then(|| {
            format!(
                "Dropped {count} findings {} already raised ({}).",
                reviewer.name,
                by_persona(counts)
            )
        })
    }));

    if dropped.code_review > 0 {
        out.push(format!(
            "Dropped {} code-review findings a persona already made.",
            dropped.code_review
        ));
    }

    out.extend(
        dropped
            .local
            .iter()
            .filter(|(_, count)| *count > 0)
            .map(|(reviewer, count)| {
                format!(
                    "Dropped {count} {} findings another reviewer already made.",
                    reviewer.name
                )
            }),
    );

    if style > 0 {
        out.push(format!(
            "Dropped {style} style nits on someone else's code ({}).",
            by_persona(&dropped.style)
        ));
    }
    let merged: Vec<String> = found
        .kept
        .iter()
        .filter(|one| one.reviewers.len() > 1)
        .map(|one| one.reviewers.join(" + "))
        .collect();

    if !merged.is_empty() {
        out.push(format!(
            "Merged {} findings raised by more than one reviewer ({}).",
            merged.len(),
            merged.join(", ")
        ));
    }

    out
}

fn ran_names(plan: Option<&Plan>, found: &Aggregate) -> Vec<String> {
    let results = &found.results;
    let local = || found.dropped.local.iter().map(|(one, _)| one.name);
    let external = |name: &str| name == CODE_REVIEW || local().any(|one| one == name);
    let planned: Vec<String> = plan.map_or_else(
        || {
            results
                .iter()
                .filter(|one| !external(&one.name))
                .map(|one| one.name.clone())
                .collect()
        },
        |one| one.personas.clone(),
    );
    let code_review = plan.is_none_or(|one| one.code_review != Some(false));
    let ran_local: Vec<String> = local()
        .filter(|&name| {
            plan.map_or_else(
                || results.iter().any(|one| one.name == name),
                |one| one.local.contains(&name),
            )
        })
        .map(str::to_owned)
        .collect();

    planned
        .into_iter()
        .chain(code_review.then(|| CODE_REVIEW.to_owned()))
        .chain(ran_local)
        .collect()
}

/// The table's status cell for a reviewer that left a result.
fn result_status(name: &str, result: &Persona) -> String {
    let reason = |fallback: &str| result.reason.clone().unwrap_or_else(|| fallback.to_owned());

    match result.status.as_deref() {
        Some("skipped") => format!("skipped ({})", reason("no reason given")),
        Some("timed-out") => format!("timed out ({})", reason("no result")),
        Some("failed") => format!("failed ({})", reason("no reason given")),
        _ if !result.in_scope => "ran (inScope:false)".to_owned(),
        _ if name == CODE_REVIEW => "ran (medium)".to_owned(),
        _ if result.findings.is_empty() => "ran (clean)".to_owned(),
        _ => "ran".to_owned(),
    }
}

fn status_of(name: &str, result: Option<&Persona>, unparsed: &[(String, String)]) -> String {
    if let Some(one) = result {
        return result_status(name, one);
    }
    if unparsed_why(name, unparsed).is_some() {
        "unparsed"
    } else {
        "no result"
    }
    .to_owned()
}

/// The coverage table: one row per reviewer that ran or was skipped, counts after the filters.
pub(super) fn table(found: &Aggregate, plan: Option<&Plan>) -> String {
    let ran = ran_names(plan, found);
    let strays = found
        .results
        .iter()
        .filter(|one| !ran.contains(&one.name))
        .map(|one| one.name.clone());
    let mut rows: Vec<[String; 5]> =
        vec![["Persona", "CR", "Nit", "Future", "Status"].map(str::to_owned)];

    for name in ran.iter().cloned().chain(strays) {
        let counts = count_of(
            found
                .kept
                .iter()
                .filter(|one| one.persona == name)
                .map(|one| one.finding.severity),
        );
        let status = status_of(
            &name,
            found.results.iter().find(|one| one.name == name),
            &found.unparsed,
        );

        rows.push([
            name,
            counts[0].to_string(),
            counts[1].to_string(),
            counts[2].to_string(),
            status,
        ]);
    }

    for (name, reason) in plan.map_or(&[][..], |one| one.skipped.as_slice()) {
        rows.push([
            name.clone(),
            "—".to_owned(),
            "—".to_owned(),
            "—".to_owned(),
            format!("skipped ({reason})"),
        ]);
    }
    let width = rows
        .iter()
        .map(|row| text_width(&row[0]))
        .max()
        .unwrap_or(0);

    rows.iter()
        .map(|row| {
            format!(
                "{}  {}  {}  {}   {}",
                cell(&row[0], width),
                pad_start(&row[1], 2),
                pad_start(&row[2], 3),
                pad_start(&row[3], 6),
                row[4]
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A kept finding with its id.
fn identified(one: &super::aggregate::Kept) -> Value {
    let finding: &Finding = &one.finding;
    let mut out = json!({
        "severity": finding.severity.name(),
        "category": finding.category,
        "file": finding.file,
        "line": finding.line,
        "summary": finding.summary,
        "detail": finding.detail,
        "suggestion": finding.suggestion,
        "persona": one.persona,
        "id": id_of(one),
    });

    if let Some(fields) = out.as_object_mut() {
        if let Some(bug) = finding.bug {
            fields.insert("bug".to_owned(), json!(bug));
        }
        let said = proof::line(finding.bug, &finding.category, &finding.proof);

        if !finding.proof.is_empty() {
            fields.insert("proof".to_owned(), json!(finding.proof));
        } else if said.is_some() {
            fields.insert("unproven".to_owned(), json!(true));
        }

        if one.reviewers.len() > 1 {
            fields.insert("reviewers".to_owned(), json!(one.reviewers));
        }
    }

    out
}

fn id_of(one: &super::aggregate::Kept) -> String {
    finding_id(
        &one.persona,
        one.finding.severity.name(),
        &one.finding.file,
        i64::from(one.finding.line),
        &one.finding.summary,
    )
}

fn names_of(one: &super::aggregate::Kept) -> Vec<String> {
    if one.reviewers.len() > 1 {
        one.reviewers.clone()
    } else {
        vec![one.persona.clone()]
    }
}

fn nit_lines(found: &Aggregate) -> Vec<Value> {
    let nits: Vec<&super::aggregate::Kept> = found
        .kept
        .iter()
        .filter(|one| one.finding.severity == Severity::Nit)
        .collect();
    let mut reviewers: Vec<String> = Vec::new();

    for name in nits.iter().flat_map(|one| names_of(one)) {
        if !reviewers.contains(&name) {
            reviewers.push(name);
        }
    }

    reviewers
        .iter()
        .map(|reviewer| {
            let ids: Vec<String> = nits
                .iter()
                .filter(|one| names_of(one).contains(reviewer))
                .map(|one| id_of(one))
                .collect();

            json!({ "reviewer": reviewer, "count": ids.len(), "ids": ids })
        })
        .collect()
}

/// The ids a mob-review may apply: change requests, and nits beside one.
fn applicable(found: &Aggregate) -> Vec<String> {
    let blocking: Vec<&Finding> = found
        .kept
        .iter()
        .filter(|one| one.finding.severity == Severity::ChangeRequested)
        .map(|one| &one.finding)
        .collect();
    let beside = |finding: &Finding| {
        blocking
            .iter()
            .any(|one| one.file == finding.file && one.line.abs_diff(finding.line) <= LINE_WINDOW)
    };

    found
        .kept
        .iter()
        .filter(|one| {
            one.finding.severity == Severity::ChangeRequested
                || (one.finding.severity == Severity::Nit && beside(&one.finding))
        })
        .map(id_of)
        .collect()
}

fn summary_finding(one: &super::aggregate::Kept) -> Value {
    let mut row = json!({
        "id": id_of(one),
        "persona": one.persona,
        "severity": one.finding.severity.name(),
        "where": format!("{}:{}", one.finding.file, one.finding.line),
        "summary": one.finding.summary,
    });

    if one.reviewers.len() > 1
        && let Some(fields) = row.as_object_mut()
    {
        fields.insert("reviewers".to_owned(), json!(one.reviewers));
    }

    row
}

fn next_steps(
    found: &Aggregate,
    tally: &[Tally],
    dir: &str,
    own: bool,
    apply: &[String],
) -> Vec<String> {
    let failed: Vec<&str> = tally
        .iter()
        .filter(|one| one.status == "failed" || one.status == "timed-out")
        .map(|one| one.name.as_str())
        .collect();
    let mut next = Vec::new();

    if !failed.is_empty() {
        next.push(format!(
            "rerun the reviewers that returned nothing usable ({}) once, then aggregate again",
            failed.join(", ")
        ));
    }

    if !found.unparsed.is_empty() {
        let files: Vec<&str> = found
            .unparsed
            .iter()
            .map(|(file, _)| file.as_str())
            .collect();

        next.push(format!(
            "say which output did not parse: {}",
            files.join(", ")
        ));
    }

    next.extend(
        found
            .bodies
            .iter()
            .filter(|(_, bodies)| *bodies > 0)
            .map(|(reviewer, _)| {
                format!(
                    "compare the {} review bodies with what is left (aggregate-cases.md)",
                    reviewer.name
                )
            }),
    );
    next.push("triage for merge, not polish, then report once with ReportFindings".to_owned());

    if own && !apply.is_empty() {
        next.push(format!("apply only the small clear-cut fixes in `apply` (apply.md). Never apply a nit with no change request at its spot. Then run: review outcome {dir} --fixed <ids of the findings you fixed> --notes <JSON of how each was fixed> --skipped <ids you left>"));
        next.push("run review mark once the fixes are committed".to_owned());
    } else if !own {
        next.push("report only. This is someone else's branch. Edit and push nothing".to_owned());
    } else if found.kept.is_empty() {
        next.push("no findings: run review mark".to_owned());
    } else {
        next.push(format!(
            "nothing to apply. Run review outcome {dir} --skipped <every id>, then run review mark"
        ));
    }

    next
}

/// The compact summary for the agent.
fn summary(found: &Aggregate, tally: &[Tally], dir: &str, own: bool) -> Value {
    let counts = count_of(found.kept.iter().map(|one| one.finding.severity));
    let failed: Vec<&str> = tally
        .iter()
        .filter(|one| one.status == "failed" || one.status == "timed-out")
        .map(|one| one.name.as_str())
        .collect();
    let coverage: Vec<Value> = tally
        .iter()
        .map(|one| {
            let mut row = json!({ "reviewer": one.name, "status": one.status, "found": one.found.iter().sum::<u64>(), "kept": one.kept.iter().sum::<u64>() });

            if let (Some(ms), Some(fields)) = (one.ms, row.as_object_mut()) {
                fields.insert("ms".to_owned(), js_number(ms));
            }

            row
        })
        .collect();
    let ranked: Vec<&super::aggregate::Kept> = found
        .kept
        .iter()
        .filter(|one| one.finding.severity != Severity::Nit)
        .collect();
    let apply = applicable(found);

    json!({
        "counts": counts_json(counts),
        "top": ranked.iter().take(SUMMARY_TOP).map(|one| summary_finding(one)).collect::<Vec<_>>(),
        "more": ranked.len().saturating_sub(SUMMARY_TOP),
        "nits": nit_lines(found),
        "apply": apply,
        "coverage": coverage,
        "failed": failed,
        "next": next_steps(found, tally, dir, own, &apply),
    })
}

/// The whole result as `aggregate.json` and the command print it.
pub(super) fn to_value(found: &Aggregate, plan: Option<&Plan>, dir: &str, own: bool) -> Value {
    let tally = tallies(found, plan);
    let dropped = &found.dropped;
    let counts = |list: &[(String, u64)]| {
        Value::Object(
            list.iter()
                .map(|(name, count)| (name.clone(), json!(count)))
                .collect(),
        )
    };

    let dropped_of: Map<String, Value> =
        std::iter::once(("codeReview".to_owned(), json!(dropped.code_review)))
            .chain(
                dropped
                    .local
                    .iter()
                    .map(|(one, count)| (one.id.to_owned(), json!(count))),
            )
            .chain(
                dropped
                    .comments
                    .iter()
                    .map(|(one, list)| (one.id.to_owned(), counts(list))),
            )
            .chain(std::iter::once((
                "style".to_owned(),
                counts(&dropped.style),
            )))
            .collect();
    let bodies = found
        .bodies
        .iter()
        .map(|(one, bodies)| (format!("{}Bodies", one.id), json!(bodies)));
    let head = json!({
        "findings": found.kept.iter().map(identified).collect::<Vec<_>>(),
        "table": table(found, plan),
        "notes": notes(found),
        "unparsed": found.unparsed.iter().map(|(file, problem)| json!({ "file": file, "problem": problem })).collect::<Vec<_>>(),
        "dropped": dropped_of,
    });
    let tail = [
        (
            "tally".to_owned(),
            Value::Array(tally.iter().map(Tally::to_value).collect()),
        ),
        ("summary".to_owned(), summary(found, &tally, dir, own)),
    ];

    Value::Object(
        head.as_object()
            .cloned()
            .into_iter()
            .flatten()
            .chain(bodies)
            .chain(tail)
            .collect(),
    )
}

/// The tally as the history record keeps it.
pub(super) fn tally_values(found: &Aggregate, plan: Option<&Plan>) -> Vec<Value> {
    tallies(found, plan).iter().map(Tally::to_value).collect()
}
