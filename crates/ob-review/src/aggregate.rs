//! `overbridge review aggregate <dir>`, the merge half: persona outputs, the comment reviewers' comments and the
//! plan. Drops what such a reviewer or a persona already said, groups what several personas raised, ranks the rest.
//!
//! Anything the command would word differently from JavaScript (a non-whole line number, a string
//! `localeCompare` orders by rules it lacks, JSON `JSON.parse` reads differently) is `Unsupported`, turned
//! into an `overbridge: <message>` refusal before anything is written.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use ob_shellview::js::{self, trim};
use serde_json::Value;

use super::locale;
use super::reviewers::{CommentReviewer, LocalReviewer};
use super::writers::{Found, finding_record};

pub(super) const CODE_REVIEW: &str = "code-review";
const RUN_STATUSES: [&str; 4] = ["ok", "failed", "timed-out", "skipped"];
const STYLE_PERSONAS: [&str; 3] = ["readability", "structure", "tests"];
const BEHAVIOUR_PERSONAS: [&str; 2] = ["failure-paths", "ui-input"];
const STOP_WORDS: [&str; 39] = [
    "the", "and", "for", "this", "that", "with", "from", "into", "when", "not", "are", "but",
    "can", "has", "have", "its", "than", "then", "there", "which", "will", "would", "should",
    "could", "may", "might", "only", "also", "here", "one", "any", "all", "use", "uses", "used",
    "using", "via", "per", "out",
];

/// Two findings on one file this many lines apart count as the same spot.
pub(super) const LINE_WINDOW: u32 = 3;
const SIMILAR_LINE_WINDOW: u32 = 8;

/// Input the aggregate refuses.
#[derive(Debug)]
pub(super) struct Unsupported;

/// A finding's severity, most severe first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Severity {
    ChangeRequested,
    Nit,
    Future,
}

impl Severity {
    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::ChangeRequested => "change-requested",
            Self::Nit => "nit",
            Self::Future => "future",
        }
    }

    fn of(name: &str) -> Option<Self> {
        [Self::ChangeRequested, Self::Nit, Self::Future]
            .into_iter()
            .find(|severity| severity.name() == name)
    }
}

#[derive(Clone, Debug)]
pub(super) struct Finding {
    pub(super) severity: Severity,
    pub(super) category: String,
    pub(super) file: String,
    pub(super) line: i32,
    pub(super) summary: String,
    pub(super) detail: String,
    pub(super) suggestion: String,
    /// Whether the reviewer calls it a possible bug.
    pub(super) bug: Option<bool>,
    pub(super) proof: String,
}

impl Finding {
    /// The same finding, with what another report of it proved when it says nothing itself.
    fn proved_by(mut self, other: &Self) -> Self {
        if self.proof.is_empty() {
            self.proof.clone_from(&other.proof);
        }
        self.bug = self.bug.or(other.bug);

        self
    }
}

/// One persona's output file.
#[derive(Debug)]
pub(super) struct Persona {
    pub(super) name: String,
    pub(super) in_scope: bool,
    pub(super) findings: Vec<Finding>,
    pub(super) status: Option<String>,
    pub(super) reason: Option<String>,
    pub(super) ms: Option<f64>,
}

/// The parts of the saved plan the aggregate reads.
#[derive(Default)]
pub(super) struct Plan {
    pub(super) personas: Vec<String>,
    pub(super) skipped: Vec<(String, String)>,
    pub(super) code_review: Option<bool>,
    /// The local reviewers the plan runs, by name.
    pub(super) local: Vec<&'static str>,
    pub(super) started_at: Option<f64>,
    pub(super) effort: Option<String>,
    pub(super) own: Option<bool>,
}

/// A whole number of milliseconds as a float, exactly.
fn exact(number: u64) -> Option<f64> {
    (number < (1 << 53))
        .then(|| format!("{number}").parse().ok())
        .flatten()
}

impl Plan {
    /// The facts of a saved `plan.json`. `Unsupported` for a plan that is not the shape `review plan` writes.
    pub(super) fn from_value(raw: &Value, local: &[LocalReviewer]) -> Result<Self, Unsupported> {
        let object = raw.as_object().ok_or(Unsupported)?;
        let list = |key: &str| object.get(key).and_then(Value::as_array).ok_or(Unsupported);
        let named =
            |one: &Value, key: &str| one.get(key).and_then(Value::as_str).map(str::to_owned);
        let flag = |key: &str| match object.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(found)) => Ok(Some(*found)),
            Some(_) => Err(Unsupported),
        };
        let started_at = match object.get("startedAt") {
            None => None,
            Some(found) => Some(found.as_u64().and_then(exact).ok_or(Unsupported)?),
        };

        Ok(Self {
            personas: list("personas")?
                .iter()
                .map(|one| named(one, "name").ok_or(Unsupported))
                .collect::<Result<_, _>>()?,
            skipped: list("skipped")?
                .iter()
                .map(|one| {
                    named(one, "name")
                        .zip(named(one, "reason"))
                        .ok_or(Unsupported)
                })
                .collect::<Result<_, _>>()?,
            code_review: flag("codeReview")?,
            local: local
                .iter()
                .filter_map(|one| {
                    flag(one.id)
                        .map(|runs| (runs == Some(true)).then_some(one.name))
                        .transpose()
                })
                .collect::<Result<_, _>>()?,
            started_at,
            effort: object
                .get("codeReviewEffort")
                .and_then(Value::as_str)
                .map(str::to_owned),
            own: flag("own")?,
        })
    }
}

pub(super) struct Output {
    pub(super) file: String,
    pub(super) text: String,
    pub(super) mtime_ms: Option<f64>,
}

pub(super) struct Input<'a> {
    pub(super) outputs: &'a [Output],
    /// Each comment reviewer with the text of its `<id>.jsonl`.
    pub(super) comments: &'a [(CommentReviewer, String)],
    pub(super) local: &'a [LocalReviewer],
    pub(super) plan: Option<&'a Plan>,
    pub(super) own: bool,
}

/// A finding that was kept, with the reviewers that raised it.
pub(super) struct Kept {
    pub(super) persona: String,
    pub(super) finding: Finding,
    pub(super) reviewers: Vec<String>,
}

impl Kept {
    /// Another reviewer raised it too: named once, its proof kept.
    fn said_again(&mut self, name: &str, finding: &Finding) {
        if same_problem(&self.finding, finding) {
            self.finding = self.finding.clone().proved_by(finding);
        }

        if !self.reviewers.iter().any(|reviewer| reviewer == name) {
            self.reviewers.push(name.to_owned());
        }
    }
}

#[derive(Default)]
pub(super) struct Dropped {
    pub(super) code_review: u64,
    /// The duplicates of each local reviewer.
    pub(super) local: Vec<(LocalReviewer, u64)>,
    /// The findings each comment reviewer had raised, counted by persona.
    pub(super) comments: Vec<(CommentReviewer, Vec<(String, u64)>)>,
    pub(super) style: Vec<(String, u64)>,
}

pub(super) struct Aggregate {
    pub(super) kept: Vec<Kept>,
    pub(super) unparsed: Vec<(String, String)>,
    pub(super) dropped: Dropped,
    /// How many review bodies each comment reviewer left.
    pub(super) bodies: Vec<(CommentReviewer, usize)>,
    pub(super) results: Vec<Persona>,
    /// The history record of each finding, by reviewer, in the order the filters met them.
    pub(super) records: Vec<(String, Value)>,
    /// When each reviewer's output was written, by reviewer: the last file wins.
    pub(super) ended_at: Vec<(String, f64)>,
}

pub(super) fn name_of(persona: &str) -> &str {
    persona.strip_prefix("persona-").unwrap_or(persona)
}

fn without_json(file: &str) -> &str {
    file.strip_suffix(".json").unwrap_or(file)
}

fn fenced(text: &str) -> Option<&str> {
    let body = trim(text).strip_prefix("```")?.strip_suffix("```")?;

    Some(trim(body.strip_prefix("json").unwrap_or(body)))
}

/// The JSON in a reply, with the code fence a model sometimes adds. None for text `JSON.parse` rejects; `Unsupported` for text it might read differently than serde.
fn parse_json(text: &str) -> Result<Option<Value>, Unsupported> {
    let inner = fenced(text).unwrap_or(text);

    match serde_json::from_str::<Value>(inner) {
        Ok(value) => Ok(Some(value)),
        Err(problem) => {
            let said = problem.to_string();

            if ["recursion", "out of range", "surrogate", "hex escape"]
                .iter()
                .any(|part| said.contains(part))
            {
                Err(Unsupported)
            } else {
                Ok(None)
            }
        }
    }
}

fn text_of(object: &serde_json::Map<String, Value>, key: &str) -> String {
    object
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// A whole number of lines, as JavaScript prints it. None for any other number.
fn whole_line(number: &serde_json::Number) -> Option<i32> {
    let value = number.as_f64()?;

    if value.fract() != 0.0 || value.abs() > 1e9 {
        return None;
    }

    format!("{value:.0}").parse().ok()
}

fn parse_finding(
    index: usize,
    raw: &Value,
    problems: &mut Vec<String>,
) -> Result<Option<Finding>, Unsupported> {
    let object = raw.as_object();
    let severity = object
        .and_then(|found| found.get("severity"))
        .and_then(Value::as_str)
        .and_then(Severity::of);
    let (Some(object), Some(severity)) = (object, severity) else {
        problems.push(format!(
            "finding {}: severity must be one of change-requested, nit, future",
            index.saturating_add(1)
        ));

        return Ok(None);
    };
    let line = match object.get("line") {
        Some(Value::Number(number)) => whole_line(number).ok_or(Unsupported)?,
        _ => 0,
    };

    Ok(Some(Finding {
        severity,
        category: text_of(object, "category"),
        file: text_of(object, "file"),
        line,
        summary: text_of(object, "summary"),
        detail: text_of(object, "detail"),
        suggestion: text_of(object, "suggestion"),
        bug: object.get("bug").and_then(Value::as_bool),
        proof: text_of(object, "proof"),
    }))
}

/// One persona output: what could be read, and a message for each thing wrong with it.
pub(super) struct Parsed {
    pub(super) result: Option<Persona>,
    pub(super) problems: Vec<String>,
}

pub(super) fn parse_result(file: &str, text: &str) -> Result<Parsed, Unsupported> {
    let wrong = |problem: &str| Parsed {
        result: None,
        problems: vec![problem.to_owned()],
    };
    let Some(raw) = parse_json(text)? else {
        return Ok(wrong("not valid JSON"));
    };
    let shape = raw.as_object().and_then(|object| {
        Some((
            object,
            object.get("persona")?.as_str()?,
            object.get("findings")?.as_array()?,
        ))
    });
    let Some((object, persona, list)) = shape else {
        return Ok(wrong("expected {persona, inScope, findings}"));
    };
    let mut problems = Vec::new();
    let mut findings = Vec::new();

    for (index, one) in list.iter().enumerate() {
        findings.extend(parse_finding(index, one, &mut problems)?);
    }
    let named = name_of(persona);
    let name = if named.is_empty() {
        name_of(without_json(file))
    } else {
        named
    };

    Ok(Parsed {
        result: Some(Persona {
            name: name.to_owned(),
            in_scope: object
                .get("inScope")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            findings,
            status: object
                .get("status")
                .and_then(Value::as_str)
                .filter(|status| RUN_STATUSES.contains(status))
                .map(str::to_owned),
            reason: Some(text_of(object, "reason")).filter(|reason| !reason.is_empty()),
            ms: object.get("ms").and_then(Value::as_f64),
        }),
        problems,
    })
}

/// One reviewer's inline comments (a file and a line) and how many review bodies there were.
fn parse_comments(text: &str) -> Result<(Vec<(String, f64)>, usize), Unsupported> {
    let mut inline = Vec::new();
    let mut bodies = 0_usize;

    for row in text.split('\n').filter(|row| !trim(row).is_empty()) {
        let Some(Value::Object(comment)) = parse_json(row)? else {
            continue;
        };

        match (
            comment.get("path").and_then(Value::as_str),
            comment.get("line").and_then(Value::as_f64),
        ) {
            (Some(path), Some(line)) => inline.push((path.to_owned(), line)),
            _ => bodies = bodies.saturating_add(1),
        }
    }

    Ok((inline, bodies))
}

const fn near(left: i32, right: i32) -> bool {
    left.abs_diff(right) <= LINE_WINDOW
}

fn near_comment(comment: f64, line: i32) -> bool {
    (comment - f64::from(line)).abs() <= f64::from(LINE_WINDOW)
}

fn words(text: &str) -> BTreeSet<String> {
    text.to_lowercase()
        .split(|found: char| {
            !(found.is_ascii_lowercase() || found.is_ascii_digit() || matches!(found, '_' | '$'))
        })
        .filter(|word| word.len() >= 3 && !STOP_WORDS.contains(word))
        .map(str::to_owned)
        .collect()
}

fn squash(text: &str) -> String {
    let lower = text.to_lowercase();

    js::words(&lower).collect::<Vec<_>>().join(" ")
}

/// Whether two summaries say much the same (`similarText`).
pub(super) fn similar_text(left: &str, right: &str) -> bool {
    if squash(left) == squash(right) {
        return true;
    }
    let (one, two) = (words(left), words(right));

    if one.is_empty() || two.is_empty() {
        return false;
    }
    let shorter = one.len().min(two.len());
    let shared = one.intersection(&two).count();

    shared >= 3 && shared.saturating_mul(5) >= shorter.saturating_mul(3)
}

fn same_problem(left: &Finding, right: &Finding) -> bool {
    left.file == right.file
        && left.line.abs_diff(right.line) <= SIMILAR_LINE_WINDOW
        && similar_text(&left.summary, &right.summary)
}

/// A finding of a persona, before it is judged.
struct Candidate {
    persona: String,
    finding: Finding,
    why: Option<Why>,
}

#[derive(Clone, Copy)]
enum Why {
    Commented(CommentReviewer),
    Style,
}

impl Why {
    const fn outcome(self) -> &'static str {
        match self {
            Self::Commented(reviewer) => reviewer.duplicate,
            Self::Style => "style-dropped",
        }
    }
}

/// What filters a finding out on its own.
struct Filter<'a> {
    inline: &'a [(CommentReviewer, Vec<(String, f64)>)],
    own: bool,
}

impl Filter<'_> {
    /// A reviewer's comment near a finding that is not blocking, or a style nit on someone else's code.
    fn why(&self, persona: &str, finding: &Finding) -> Option<Why> {
        let commented = || {
            self.inline.iter().find(|(_, comments)| {
                comments
                    .iter()
                    .any(|(path, line)| *path == finding.file && near_comment(*line, finding.line))
            })
        };

        if finding.severity != Severity::ChangeRequested
            && let Some((reviewer, _)) = commented()
        {
            return Some(Why::Commented(*reviewer));
        }

        (!self.own && finding.severity == Severity::Nit && STYLE_PERSONAS.contains(&persona))
            .then_some(Why::Style)
    }
}

fn bump(counts: &mut Vec<(String, u64)>, key: &str) {
    if let Some((_, count)) = counts.iter_mut().find(|(name, _)| name == key) {
        *count = count.saturating_add(1);
    } else {
        counts.push((key.to_owned(), 1));
    }
}

fn drop_for(dropped: &mut Dropped, why: Why, persona: &str) {
    match why {
        Why::Commented(reviewer) => {
            if let Some((_, counts)) = dropped
                .comments
                .iter_mut()
                .find(|(one, _)| one.id == reviewer.id)
            {
                bump(counts, persona);
            }
        }
        Why::Style => bump(&mut dropped.style, persona),
    }
}

fn tests_versus_behaviour(left: &str, right: &str) -> bool {
    (left == "tests" && BEHAVIOUR_PERSONAS.contains(&right))
        || (right == "tests" && BEHAVIOUR_PERSONAS.contains(&left))
}

fn text_order(left: &str, right: &str) -> Ordering {
    locale::compare(left, right)
}

/// The order a list of findings is ranked in: severity, then the reviewer's place in the panel, then reviewer, file, line.
fn ranked(order: &[String], left: (&str, &Finding), right: (&str, &Finding)) -> Ordering {
    let rank = |persona: &str| {
        order
            .iter()
            .position(|name| name == persona)
            .unwrap_or(order.len())
    };

    left.1
        .severity
        .cmp(&right.1.severity)
        .then_with(|| rank(left.0).cmp(&rank(right.0)))
        .then_with(|| text_order(left.0, right.0))
        .then_with(|| text_order(&left.1.file, &right.1.file))
        .then_with(|| left.1.line.cmp(&right.1.line))
}

struct Group {
    lead: usize,
    members: Vec<usize>,
}

/// Group the candidates (by index) that say one problem; each group's first is its lead.
fn group(judged: &[Candidate], order: &[String]) -> Vec<Group> {
    let mut sorted: Vec<usize> = (0..judged.len())
        .filter(|index| judged.get(*index).is_some_and(|one| one.why.is_none()))
        .collect();

    sorted.sort_by(
        |left, right| match (judged.get(*left), judged.get(*right)) {
            (Some(one), Some(two)) => ranked(
                order,
                (&one.persona, &one.finding),
                (&two.persona, &two.finding),
            ),
            _ => Ordering::Equal,
        },
    );
    let mut groups: Vec<Group> = Vec::new();

    for index in sorted {
        let Some(this) = judged.get(index) else {
            continue;
        };
        let hit = groups.iter_mut().find(|found| {
            let Some(lead) = judged.get(found.lead) else {
                return false;
            };

            !found.members.iter().any(|member| {
                judged
                    .get(*member)
                    .is_some_and(|one| one.persona == this.persona)
            }) && !tests_versus_behaviour(&lead.persona, &this.persona)
                && same_problem(&lead.finding, &this.finding)
        });

        match hit {
            Some(found) => found.members.push(index),
            None => groups.push(Group {
                lead: index,
                members: vec![index],
            }),
        }
    }

    groups
}

fn record(records: &mut Vec<(String, Value)>, persona: &str, finding: &Finding, outcome: &str) {
    records.push((
        persona.to_owned(),
        finding_record(
            &Found {
                persona,
                severity: finding.severity.name(),
                category: &finding.category,
                file: &finding.file,
                line: i64::from(finding.line),
                summary: &finding.summary,
            },
            outcome,
        ),
    ));
}

/// The kept finding, if any, whose nearby finding of the same or higher severity already says `finding`: a nit never hides a defect.
fn find_said(kept: &[Kept], survivors: &[usize], finding: &Finding) -> Option<usize> {
    survivors.iter().copied().find(|index| {
        kept.get(*index).is_some_and(|said| {
            said.finding.file == finding.file
                && (near(said.finding.line, finding.line) || same_problem(&said.finding, finding))
                && said.finding.severity <= finding.severity
        })
    })
}

struct State<'a> {
    filter: &'a Filter<'a>,
    kept: Vec<Kept>,
    survivors: Vec<usize>,
    dropped: Dropped,
    records: Vec<(String, Value)>,
}

impl State<'_> {
    /// One finding of an external reviewer: folded into a survivor that says it, dropped by a filter, or kept (and added to `own`).
    fn place(&mut self, name: &str, finding: &Finding, own: &mut Vec<usize>) {
        if let Some(said) = find_said(&self.kept, &self.survivors, finding) {
            let local = self.dropped.local.iter_mut();

            if let Some((_, count)) = local.into_iter().find(|(one, _)| one.name == name) {
                *count = count.saturating_add(1);
            } else {
                self.dropped.code_review = self.dropped.code_review.saturating_add(1);
            }

            if let Some(found) = self.kept.get_mut(said) {
                found.said_again(name, finding);
            }
            record(&mut self.records, name, finding, "duplicate");

            return;
        }

        if let Some(why) = self.filter.why(name, finding) {
            drop_for(&mut self.dropped, why, name);
            record(&mut self.records, name, finding, why.outcome());

            return;
        }
        own.push(self.kept.len());
        self.kept.push(Kept {
            persona: name.to_owned(),
            finding: finding.clone(),
            reviewers: vec![name.to_owned()],
        });
        record(&mut self.records, name, finding, "open");
    }

    /// Code-review, then each local reviewer: each is deduped against the personas' survivors and those of the external reviewer before it.
    fn external(&mut self, results: &[Persona], names: &[&str]) {
        for &name in names {
            for result in results.iter().filter(|one| one.name == name) {
                self.place_all(name, &result.findings);
            }
        }
    }

    /// Every finding of one external reviewer's output; the ones it keeps become survivors for the next output.
    fn place_all(&mut self, name: &str, findings: &[Finding]) {
        let mut own = Vec::new();

        for finding in findings {
            self.place(name, finding, &mut own);
        }
        self.survivors.extend(own);
    }
}

struct Collected {
    results: Vec<Persona>,
    unparsed: Vec<(String, String)>,
    ended_at: Vec<(String, f64)>,
}

/// The parsed outputs, what could not be parsed, and when each reviewer's output was written.
fn collect(outputs: &[Output]) -> Result<Collected, Unsupported> {
    let mut found = Collected {
        results: Vec::new(),
        unparsed: Vec::new(),
        ended_at: Vec::new(),
    };

    for output in outputs {
        let parsed = parse_result(&output.file, &output.text)?;

        let Some(result) = parsed.result else {
            found
                .unparsed
                .push((output.file.clone(), parsed.problems.join("; ")));

            continue;
        };

        if let Some(at) = output.mtime_ms {
            found.ended_at.retain(|(name, _)| *name != result.name);
            found.ended_at.push((result.name.clone(), at));
        }
        found.results.push(result);
        found.unparsed.extend(
            parsed
                .problems
                .into_iter()
                .map(|problem| (output.file.clone(), problem)),
        );
    }

    Ok(found)
}

/// A name JavaScript orders ahead of the other keys of an object: a canonical array index.
fn is_index(name: &str) -> bool {
    let canonical = name == "0" || (!name.starts_with('0') && !name.is_empty());

    canonical
        && name.bytes().all(|byte| byte.is_ascii_digit())
        && name.parse::<u32>().is_ok_and(|index| index < u32::MAX)
}

/// One finding for a group, proved by every member.
fn merged(one_group: &Group, judged: &[Candidate]) -> Option<Kept> {
    let lead = judged.get(one_group.lead)?;
    let members = || {
        one_group
            .members
            .iter()
            .filter_map(|member| judged.get(*member))
    };

    Some(Kept {
        persona: lead.persona.clone(),
        finding: members().fold(lead.finding.clone(), |kept, one| {
            kept.proved_by(&one.finding)
        }),
        reviewers: members().map(|one| one.persona.clone()).collect(),
    })
}

/// Merge, filter and rank.
pub(super) fn aggregate(input: &Input<'_>) -> Result<Aggregate, Unsupported> {
    let found = collect(input.outputs)?;
    let (inline, bodies): (Vec<_>, Vec<_>) = input
        .comments
        .iter()
        .map(|(reviewer, text)| {
            parse_comments(text).map(|(inline, bodies)| ((*reviewer, inline), (*reviewer, bodies)))
        })
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .unzip();
    let external: Vec<&str> = std::iter::once(CODE_REVIEW)
        .chain(input.local.iter().map(|one| one.name))
        .collect();
    let names_ok = found.results.iter().all(|one| {
        !is_index(&one.name)
            && locale::known(&one.name)
            && one
                .findings
                .iter()
                .all(|finding| locale::known(&finding.file))
    });

    if !names_ok {
        return Err(Unsupported);
    }
    let order: Vec<String> = input
        .plan
        .map_or_default(|plan| plan.personas.clone())
        .into_iter()
        .chain(external.iter().map(|name| (*name).to_owned()))
        .collect();
    let filter = Filter {
        inline: &inline,
        own: input.own,
    };
    let judged: Vec<Candidate> = found
        .results
        .iter()
        .filter(|one| !external.contains(&one.name.as_str()))
        .flat_map(|one| {
            one.findings.iter().map(|finding| Candidate {
                persona: one.name.clone(),
                finding: finding.clone(),
                why: filter.why(&one.name, finding),
            })
        })
        .collect();
    let groups = group(&judged, &order);
    let mut state = State {
        filter: &filter,
        kept: Vec::new(),
        survivors: Vec::new(),
        dropped: Dropped {
            local: input.local.iter().map(|one| (*one, 0)).collect(),
            comments: input
                .comments
                .iter()
                .map(|(one, _)| (*one, Vec::new()))
                .collect(),
            ..Dropped::default()
        },
        records: Vec::new(),
    };

    for (index, one) in judged.iter().enumerate() {
        let outcome = match one.why {
            Some(why) => {
                drop_for(&mut state.dropped, why, &one.persona);

                why.outcome()
            }
            None if groups.iter().any(|one_group| one_group.lead == index) => "open",
            None => "duplicate",
        };

        record(&mut state.records, &one.persona, &one.finding, outcome);
    }

    state
        .kept
        .extend(groups.iter().filter_map(|one| merged(one, &judged)));
    state.survivors = (0..state.kept.len()).collect();
    state.external(&found.results, &external);
    let mut kept = state.kept;

    kept.sort_by(|left, right| {
        ranked(
            &order,
            (&left.persona, &left.finding),
            (&right.persona, &right.finding),
        )
    });

    Ok(Aggregate {
        kept,
        unparsed: found.unparsed,
        dropped: state.dropped,
        bodies,
        results: found.results,
        records: state.records,
        ended_at: found.ended_at,
    })
}

#[cfg(test)]
mod pattern_tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_reply_may_wrap_its_json_in_one_code_fence() {
        let cases = [
            ("[1]", Some(json!([1]))),
            ("```\n[1]\n```", Some(json!([1]))),
            ("  ```json\n[1]\n```  \n", Some(json!([1]))),
            ("```json[1]```", Some(json!([1]))),
            ("\u{feff}```\u{a0}[1]\u{a0}```", Some(json!([1]))),
            ("```yaml\n[1]\n```", None),
            ("```\n[1]", None),
            ("[1]\n```", None),
            ("see ```[1]```", None),
            ("```", None),
        ];

        for (reply, want) in cases {
            assert_eq!(parse_json(reply).ok().flatten(), want, "{reply:?}");
        }
    }

    #[test]
    fn summaries_compare_with_case_and_spacing_folded() {
        let cases = [
            ("  A\t\n B\u{a0}c ", "a b c"),
            ("\u{feff}x\u{2028}y", "x y"),
            (" \n ", ""),
        ];

        for (text, want) in cases {
            assert_eq!(squash(text), want, "{text:?}");
        }
    }
}
