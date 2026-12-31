//! What became of a finished workspace, templated from its outcome record. The same record always reads the same.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use ob_fs::outcome::{
    Benchmark, Check, CheckResult, Checks, Disposition, End, EndStep, Finding, Layer, Outcome,
    PullRequest, Receipt,
};
use ob_proto::gui::{
    CostTotals, Finished, FinishedCheck, FinishedDecision, FinishedFacts, FinishedLeft,
    FinishedLink, FinishedRelease, FinishedRestart, FinishedRow, FinishedStep, FinishedSummary,
    ReleaseStep, ReleaseStepState, StepStatus, Unreleased,
};
use ob_state::StepKey;
use serde::Deserialize;

use crate::repos::{self, ReleasesIn};

/// The list of finished workspaces.
#[derive(Debug, Default, Deserialize)]
pub struct ListInput {
    /// Every outcome record by workspace name.
    pub records: BTreeMap<String, Outcome>,
    /// The workspaces that still exist.
    pub live: Vec<String>,
    /// What the Repos screen reads of each repo's releases.
    #[serde(default)]
    pub releases: Option<ReleasesIn>,
    #[serde(default)]
    pub now: u64,
}

/// One workspace's summary.
#[derive(Debug, Default, Deserialize)]
pub struct Input {
    pub ws: String,
    /// The metadata folder, which the record's file paths are relative to.
    pub meta: String,
    pub record: Outcome,
    /// The text of each retained text receipt, by its path in the record.
    #[serde(default)]
    pub texts: BTreeMap<String, String>,
    /// Its totals, when anything of them is recorded.
    #[serde(default)]
    pub cost: Option<CostTotals>,
    #[serde(default)]
    pub restart: Option<FinishedRestart>,
    #[serde(default)]
    pub releases: Option<ReleasesIn>,
    #[serde(default)]
    pub now: u64,
    /// The cached work list, which names the follow-up tickets.
    #[serde(default)]
    pub tickets: Vec<Ticket>,
}

/// One row of the cached work list.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Ticket {
    #[serde(default)]
    pub repo: String,
    pub id: String,
    pub title: String,
    pub url: String,
}

/// Which of a record's files are shown as text in place.
#[must_use]
pub fn is_text(file: &str) -> bool {
    has_extension(file, &["md", "markdown", "txt", "log"])
}

fn is_image(file: &str) -> bool {
    has_extension(file, &["png", "jpg", "jpeg", "gif", "webp", "svg"])
}

fn has_extension(file: &str, wanted: &[&str]) -> bool {
    Path::new(file)
        .extension()
        .and_then(|found| found.to_str())
        .is_some_and(|found| wanted.iter().any(|one| found.eq_ignore_ascii_case(one)))
}

/// Text a tool or an agent wrote, as one markdown line that draws no markup of its own.
fn plain(text: &str) -> String {
    text.chars()
        .map(|found| if found.is_control() { ' ' } else { found })
        .fold(String::new(), |mut out, found| {
            if matches!(
                found,
                '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|' | '!'
            ) {
                out.push('\\');
            }
            out.push(found);
            out
        })
}

fn drawn_as_is(text: &str) -> String {
    text.chars()
        .map(|found| if found.is_control() { ' ' } else { found })
        .collect()
}

fn ended(record: &Outcome) -> String {
    let merged = record
        .layers
        .values()
        .filter_map(|layer| layer.pr.as_ref())
        .any(|pr| pr.state.as_deref() == Some("merged"));
    let Some(end) = &record.end else {
        return if merged {
            "merged".to_owned()
        } else {
            "end not recorded".to_owned()
        };
    };

    match &end.reason {
        Some(reason) => format!(
            "ended with no PR: {}",
            reason.replace(char::is_control, " ")
        ),
        None if merged => "merged".to_owned(),
        None => format!("removed ({})", end.cause),
    }
}

fn ended_at(record: &Outcome) -> u64 {
    record.end.as_ref().map_or(record.updated_at, |end| end.at)
}

/// The repos `record` held; an older record names them only on its layers.
#[must_use]
pub fn repos(record: &Outcome) -> Vec<String> {
    let held = record.end.iter().flat_map(|end| end.repos.iter().cloned());
    let layered = record.layers.values().map(|layer| layer.repo.clone());
    let named: BTreeSet<String> = held
        .chain(layered)
        .filter(|repo| !repo.is_empty())
        .collect();

    named.into_iter().collect()
}

/// The sum over every PR; `None` with no PR, or when one of them has no count.
fn total(record: &Outcome, count: fn(&PullRequest) -> Option<u64>) -> Option<u64> {
    let counts = record
        .layers
        .values()
        .filter_map(|layer| layer.pr.as_ref())
        .map(count)
        .collect::<Option<Vec<u64>>>()?;

    (!counts.is_empty()).then(|| counts.into_iter().fold(0, u64::saturating_add))
}

fn answered(end: &End) -> impl Iterator<Item = FinishedDecision> + '_ {
    end.answers.iter().map(|one| {
        let note = one
            .note
            .as_ref()
            .map_or_else(String::new, |note| format!(" ({note})"));

        FinishedDecision {
            what: drawn_as_is(&format!("{} \u{2192} {}{note}", one.question, one.answer)),
            who: Some("you".to_owned()),
            at: Some(one.at),
        }
    })
}

/// Every layer's review findings, once open and once settled at most.
fn findings(record: &Outcome) -> impl Iterator<Item = &Finding> {
    let held: BTreeMap<(&str, bool), &Finding> = record
        .layers
        .values()
        .filter_map(|layer| layer.review.as_ref())
        .flat_map(|review| &review.findings)
        .map(|finding| {
            let open = finding.disposition == Disposition::Open;

            ((finding.id.as_str(), open), finding)
        })
        .collect();

    held.into_values()
}

fn said(finding: &Finding) -> &str {
    finding.summary.as_deref().unwrap_or(&finding.id)
}

fn disposed(finding: &Finding) -> Option<FinishedDecision> {
    let became = match finding.disposition {
        Disposition::Open => return None,
        Disposition::Fixed => "Fixed",
        Disposition::Dismissed => "Dismissed",
    };
    let why = finding
        .reason
        .as_ref()
        .filter(|_| finding.disposition == Disposition::Dismissed)
        .map_or_else(String::new, |reason| format!(" ({reason})"));

    Some(FinishedDecision {
        what: drawn_as_is(&format!("{became}: {}{why}", said(finding))),
        who: finding.by.clone(),
        at: finding.at,
    })
}

/// Every layer's decided proposals; the user decides each one.
fn proposed(record: &Outcome) -> impl Iterator<Item = FinishedDecision> + '_ {
    record
        .layers
        .values()
        .filter_map(|layer| layer.proposals.as_ref())
        .flatten()
        .filter_map(|one| {
            let became = match one.decision.as_str() {
                "approved" => "Approved",
                "denied" => "Denied",
                "changed" => "Asked for changes to",
                "edited" => "Edited",
                _ => return None,
            };

            Some(FinishedDecision {
                what: drawn_as_is(&format!("{became} {} proposal for {}", one.kind, one.file)),
                who: Some("you".to_owned()),
                at: one.at,
            })
        })
}

fn decisions(record: &Outcome) -> Vec<FinishedDecision> {
    let mut all: Vec<FinishedDecision> = record
        .end
        .iter()
        .flat_map(answered)
        .chain(findings(record).filter_map(disposed))
        .chain(proposed(record))
        .collect();
    all.sort_by_key(|one| (one.at.is_none(), one.at));

    all
}

/// The ticket `id` names: one in a repo the workspace held, else the only one with that id.
fn ticket<'a>(tickets: &'a [Ticket], repos: &[String], id: &str) -> Option<&'a Ticket> {
    let bare = |id: &str| id.trim_start_matches('#').to_owned();
    let wanted = bare(id);
    let named: Vec<&Ticket> = tickets
        .iter()
        .filter(|one| bare(&one.id) == wanted)
        .collect();

    named
        .iter()
        .find(|one| repos.contains(&one.repo))
        .or_else(|| named.first().filter(|_| named.len() == 1))
        .copied()
}

/// The page of ticket `id` beside the pull requests, when they all sit under one repository.
fn beside_the_pr(record: &Outcome, id: &str) -> Option<String> {
    let number = id.trim_start_matches('#');
    let bases: BTreeSet<&str> = record
        .layers
        .values()
        .filter_map(|layer| layer.pr.as_ref()?.url.as_deref()?.rsplit_once("/pull/"))
        .map(|(base, _)| base)
        .collect();
    let base = bases.first().filter(|_| bases.len() == 1)?;

    number
        .parse::<u64>()
        .ok()
        .map(|number| format!("{base}/issues/{number}"))
}

fn left(record: &Outcome, tickets: &[Ticket]) -> Vec<FinishedLeft> {
    let held = repos(record);
    let follow_ups = record.end.iter().flat_map(|end| &end.follow_ups).map(|id| {
        let found = ticket(tickets, &held, id);

        FinishedLeft {
            id: Some(drawn_as_is(id)),
            text: found.map(|one| drawn_as_is(&one.title)),
            url: found
                .map(|one| one.url.clone())
                .or_else(|| beside_the_pr(record, id)),
        }
    });
    let open = findings(record)
        .filter(|finding| finding.disposition == Disposition::Open)
        .map(|finding| {
            let place = finding
                .location
                .as_ref()
                .map_or_else(String::new, |place| format!(" ({place})"));

            FinishedLeft {
                id: None,
                text: Some(drawn_as_is(&format!("{}{place}", said(finding)))),
                url: None,
            }
        });

    follow_ups.chain(open).collect()
}

fn facts(record: &Outcome, tickets: &[Ticket]) -> FinishedFacts {
    let end = record.end.as_ref();
    let cost = end.and_then(|end| end.cost).unwrap_or_default();
    let prs = || record.layers.values().filter_map(|layer| layer.pr.as_ref());
    // the PR that says how the work ended, else the first
    let in_state = |state: &str| prs().find(|pr| pr.state.as_deref() == Some(state));
    let pr = in_state("merged")
        .or_else(|| in_state("closed"))
        .or_else(|| prs().next());
    let ci: Vec<_> = prs().filter_map(|pr| pr.checks.as_ref()).collect();
    let summed = |count: fn(&Checks) -> u64| {
        (!ci.is_empty()).then(|| ci.iter().map(|one| count(one)).fold(0, u64::saturating_add))
    };

    // stacked PR numbers rise from the bottom layer up
    let mut layers: Vec<_> = record.layers.values().collect();
    layers.sort_by_key(|layer| layer.pr.as_ref().map(|pr| pr.number));
    let shipped: Vec<&str> = layers
        .iter()
        .filter_map(|layer| layer.shipped.as_deref())
        .collect();

    FinishedFacts {
        shipped: (!shipped.is_empty()).then(|| shipped.join("\n\n")),
        follow_ups: end
            .map(|end| end.follow_ups.clone())
            .filter(|ids| !ids.is_empty()),
        decisions: decisions(record),
        left: left(record, tickets),
        repos: repos(record),
        item: end.and_then(|end| end.item.clone()),
        priority: end.and_then(|end| end.priority.clone()),
        pr_title: pr.and_then(|pr| pr.title.clone()),
        pr_url: pr.and_then(|pr| pr.url.clone()),
        pr_state: pr
            .and_then(|pr| pr.state.clone())
            .filter(|state| state == "merged" || state == "closed"),
        by: pr.and_then(|pr| pr.by.clone()),
        added: total(record, |pr| pr.additions),
        removed: total(record, |pr| pr.deletions),
        agent_ms: cost.agent_ms,
        waiting_ms: cost.waiting_ms,
        tool_calls: cost.tool_calls,
        context_pct: cost.context_pct,
        checks_passed: summed(|checks| checks.passed),
        checks_failed: summed(|checks| u64::try_from(checks.failing.len()).unwrap_or(u64::MAX)),
    }
}

/// The record's words a search reads that the row does not draw.
fn summary_texts(record: &Outcome) -> Vec<String> {
    let titles = record
        .layers
        .values()
        .filter_map(|layer| layer.pr.as_ref()?.title.clone());
    let follow_ups = record.end.iter().flat_map(|end| end.follow_ups.clone());

    titles.chain(follow_ups).collect()
}

/// Where `record`'s change is, from its pull request that most needs a look; none while nothing speaks for them all.
fn release(record: &Outcome, releases: Option<&ReleasesIn>, now: u64) -> Option<FinishedRelease> {
    record
        .layers
        .values()
        .filter_map(|layer| {
            let pr = layer.pr.as_ref()?;
            // a closed PR never releases
            if pr.state.as_deref() == Some("closed") {
                return None;
            }

            let read = repos::release_of(&layer.repo, releases, now)?;
            let is_it = |merge: &&Unreleased| Some(merge.url.as_str()) == pr.url.as_deref();
            let found = |steps: Vec<ReleaseStep>, released: Option<String>| FinishedRelease {
                repo: layer.repo.clone(),
                steps,
                released,
            };

            let ranked = match read.pending.iter().flatten().find(is_it) {
                Some(merge) if merge.after_steps => ((0, 0), Some(found(Vec::new(), None))),
                Some(_) => (
                    (1, urgency(&read.steps)),
                    Some(found(read.steps.clone(), None)),
                ),
                None => read
                    .last
                    .iter()
                    .find(is_it)
                    .and_then(|_| read.latest.clone())
                    // a PR the read does not name: nothing may claim the whole record is out
                    .map_or(((2, 0), None), |latest| {
                        ((3, 0), Some(found(Vec::new(), Some(latest))))
                    }),
            };

            Some((layer.repo.as_str(), ranked))
        })
        // one answer a repository first, then the repository that most needs a look
        .fold(BTreeMap::new(), |mut repos, (repo, ranked)| {
            let kept = repos.entry(repo).or_insert_with(|| ranked.clone());
            if ranked.0 < kept.0 {
                *kept = ranked;
            }

            repos
        })
        .into_values()
        .min_by_key(|(rank, _)| across_repos(*rank))
        .and_then(|(_, found)| found)
}

/// A failure or an approval in one repository outranks a merge that only waits in another.
const fn across_repos(rank: (usize, usize)) -> (usize, usize) {
    match rank {
        (1, urgency @ (0 | 1)) => (0, urgency),
        (0, _) => (1, 0),
        (1, urgency) => (2, urgency),
        (after, within) => (after.saturating_add(1), within),
    }
}

/// Sorts first the steps that most need a look: a failure, then an approval, then the earliest unfinished.
fn urgency(steps: &[ReleaseStep]) -> usize {
    let has = |state: ReleaseStepState| steps.iter().any(|step| step.state == state);
    match (
        has(ReleaseStepState::Failed),
        has(ReleaseStepState::Waiting),
    ) {
        (true, _) => 0,
        (false, true) => 1,
        (false, false) => steps
            .iter()
            .take_while(|step| step.state == ReleaseStepState::Done)
            .count()
            .saturating_add(2),
    }
}

#[must_use]
pub fn list(input: &ListInput) -> Finished {
    let mut rows: Vec<FinishedRow> = input
        .records
        .iter()
        .filter(|(ws, _)| !input.live.contains(ws))
        .map(|(ws, record)| FinishedRow {
            ws: ws.clone(),
            title: record.end.as_ref().and_then(|end| end.title.clone()),
            ended: ended(record),
            at: ended_at(record),
            repos: repos(record),
            item: record.end.as_ref().and_then(|end| end.item.clone()),
            priority: record.end.as_ref().and_then(|end| end.priority.clone()),
            summary: summary_texts(record),
            release: release(record, input.releases.as_ref(), input.now),
        })
        .collect();

    rows.sort_by(|left, right| right.at.cmp(&left.at).then_with(|| left.ws.cmp(&right.ws)));

    Finished { rows }
}

fn status(state: &str) -> Option<StepStatus> {
    match state {
        "pending" => Some(StepStatus::Pending),
        "running" => Some(StepStatus::Running),
        "done" => Some(StepStatus::Done),
        "failed" => Some(StepStatus::Failed),
        "skipped" => Some(StepStatus::Skipped),
        "not-needed" => Some(StepStatus::NotNeeded),
        _ => None,
    }
}

/// What one step adds to its state line.
#[derive(Default)]
struct Body {
    lines: Vec<String>,
    images: Vec<String>,
    links: Vec<FinishedLink>,
    checks: Vec<FinishedCheck>,
}

const fn result(last: CheckResult) -> &'static str {
    match last {
        CheckResult::Passed => "passed",
        CheckResult::Failed => "failed",
        CheckResult::Killed => "killed",
    }
}

fn finished_check(check: &Check) -> FinishedCheck {
    let took = check.run_ms.map_or_else(String::new, |ms| {
        format!(", last took {}.{} s", ms / 1000, ms % 1000 / 100)
    });
    let reused = match check.reused {
        0 => String::new(),
        times => format!(", reused {times} time(s)"),
    };
    let last_reused = if check.last_reused {
        " (last answer reused)"
    } else {
        ""
    };

    FinishedCheck {
        layer: None,
        command: drawn_as_is(&check.command),
        passed: matches!(check.last, CheckResult::Passed),
        detail: format!(
            "{}, {} run(s){took}{reused}{last_reused}",
            result(check.last),
            check.runs
        ),
    }
}

fn median(runs: &[f64]) -> Option<f64> {
    let mut sorted = runs.to_vec();

    sorted.sort_by(f64::total_cmp);
    let (lower, upper) = sorted.split_at(sorted.len() / 2);
    let above = *upper.first()?;

    match lower.last() {
        Some(below) if lower.len() == upper.len() => Some(f64::midpoint(*below, above)),
        Some(_) | None => Some(above),
    }
}

fn side(runs: &[f64], unit: &str) -> String {
    median(runs).map_or_else(
        || "not measured".to_owned(),
        |value| format!("{value} {} ({} runs)", plain(unit), runs.len()),
    )
}

fn benchmark_line(bench: &Benchmark) -> String {
    let target = bench.target.map_or_else(
        || "none".to_owned(),
        |value| format!("{value} {}", plain(&bench.unit)),
    );

    format!(
        "- {}: before {}, after {}, target {target}; setup: {}",
        plain(&bench.name),
        side(&bench.before, &bench.unit),
        side(&bench.after, &bench.unit),
        plain(&bench.setup)
    )
}

fn receipt(input: &Input, one: &Receipt, body: &mut Body) {
    let title = plain(&one.title);

    if let Some(why) = &one.waived {
        body.lines
            .push(format!("- {title}: waived, {}", plain(why)));
        return;
    }
    body.lines.push(format!("- {title} ({})", plain(&one.kind)));
    if let Some(url) = &one.url {
        body.links.push(FinishedLink {
            label: one.title.clone(),
            target: url.clone(),
        });
    }
    for file in &one.files {
        let path = format!("{}/{file}", input.meta);

        if is_image(file) {
            body.images.push(path);
        } else if let Some(text) = input.texts.get(file) {
            body.lines.push(format!("\n{}\n", shown(file, text)));
        } else {
            body.links.push(FinishedLink {
                label: one.title.clone(),
                target: path,
            });
        }
    }
}

/// A captured file as markdown: markdown without images, which could fetch from anywhere when drawn, and
/// anything else fenced so that it reads as printed.
fn shown(file: &str, text: &str) -> String {
    if has_extension(file, &["md", "markdown"]) {
        let parts: Vec<&str> = text.split('[').collect();
        let last = parts.len().saturating_sub(1);
        let safe: Vec<&str> = parts
            .iter()
            .enumerate()
            .map(|(at, part)| {
                if at < last {
                    part.trim_end_matches('!')
                } else {
                    part
                }
            })
            .collect();

        let safe = safe.join("[");

        // the GUI loads an HTML image too, so markdown holding one is shown as source
        if !safe.to_ascii_lowercase().contains("<im") {
            return safe;
        }
    }
    let longest = text
        .split(|found| found != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat(longest.saturating_add(1).max(3));

    format!("{fence}\n{}\n{fence}", text.trim_end_matches('\n'))
}

/// What `layer` recorded for `key`; `None` when that section was not recorded.
fn section(input: &Input, key: StepKey, layer: &Layer) -> Option<Body> {
    let mut body = Body::default();

    match key {
        StepKey::Checks => body
            .checks
            .extend(layer.checks.as_ref()?.iter().map(finished_check)),
        StepKey::Baseline | StepKey::Benchmark => {
            let held = layer.benchmarks.as_ref()?;

            body.lines.push(format!("{} benchmark(s)", held.len()));
            body.lines.extend(held.iter().map(benchmark_line));
        }
        StepKey::Receipts => {
            for one in layer.receipts.as_ref()? {
                receipt(input, one, &mut body);
            }
        }
        StepKey::Review => {
            let review = layer.review.as_ref()?;
            let personas: Vec<String> = review.personas.iter().map(|name| plain(name)).collect();

            body.lines.push(format!(
                "{} finding(s) from {}",
                review.findings.len(),
                personas.join(", ")
            ));
            body.lines.extend(review.findings.iter().map(|finding| {
                let became = match finding.disposition {
                    Disposition::Open => "open",
                    Disposition::Fixed => "fixed",
                    Disposition::Dismissed => "dismissed",
                };
                let why = finding
                    .reason
                    .as_deref()
                    .map_or_else(String::new, |why| format!(", {}", plain(why)));

                let what = finding.summary.as_deref().unwrap_or(&finding.id);
                let location = finding
                    .location
                    .as_deref()
                    .map_or_else(String::new, |at| format!(" ({})", plain(at)));

                format!(
                    "- {} {}{location}: {became}{why}",
                    plain(&finding.severity),
                    plain(what)
                )
            }));
        }
        StepKey::Proposals => {
            let held = layer.proposals.as_ref()?;

            body.lines.push(format!("{} proposal(s)", held.len()));
            body.lines.extend(held.iter().map(|one| {
                format!(
                    "- {} {}: {}, {}",
                    plain(&one.kind),
                    plain(&one.file),
                    plain(&one.why),
                    plain(&one.decision)
                )
            }));
        }
        StepKey::Pr => {
            let pr = layer.pr.as_ref()?;
            let state = pr.state.as_deref().unwrap_or("state not recorded");

            body.lines
                .push(format!("PR {}: {}", pr.number, plain(state)));
            body.links.extend(pr.url.iter().map(|url| FinishedLink {
                label: format!("PR {}", pr.number),
                target: url.clone(),
            }));
        }
        StepKey::Ci => {
            let checks = layer.pr.as_ref()?.checks.as_ref()?;

            body.lines.push(format!(
                "{} passed, {} pending, {} failing",
                checks.passed,
                checks.pending,
                checks.failing.len()
            ));
            body.lines.extend(
                checks
                    .failing
                    .iter()
                    .map(|name| format!("- {}", plain(name))),
            );
        }
        StepKey::HumanReview => body
            .lines
            .push(plain(layer.pr.as_ref()?.review.as_deref()?)),
        StepKey::Plan
        | StepKey::Implement
        | StepKey::Captures
        | StepKey::UserReview
        | StepKey::AiReview
        | StepKey::Merge
        | StepKey::Outcome
        | StepKey::FollowUps => return None,
    }

    Some(body)
}

/// Whether the record has a section for `key` at all.
const fn has_section(key: StepKey) -> bool {
    matches!(
        key,
        StepKey::Checks
            | StepKey::Baseline
            | StepKey::Benchmark
            | StepKey::Receipts
            | StepKey::Review
            | StepKey::Proposals
            | StepKey::Pr
            | StepKey::Ci
            | StepKey::HumanReview
    )
}

fn name_of(key: StepKey) -> String {
    serde_json::to_value(key)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn step(input: &Input, key: StepKey, end: Option<&EndStep>) -> FinishedStep {
    let state = end.and_then(|step| status(&step.state));
    let mut all = Body::default();
    let layered = input.record.layers.len() > 1;

    for (name, layer) in &input.record.layers {
        let Some(found) = section(input, key, layer) else {
            continue;
        };
        // a check carries its layer itself, as it is drawn apart from the body
        if layered && key != StepKey::Checks {
            all.lines.push(format!("\n**{}**\n", plain(name)));
        }
        all.lines.extend(found.lines);
        all.images.extend(found.images);
        all.links.extend(found.links);
        all.checks
            .extend(found.checks.into_iter().map(|check| FinishedCheck {
                layer: layered.then(|| drawn_as_is(name)),
                ..check
            }));
    }
    if key == StepKey::FollowUps {
        let ids = input.record.end.iter().flat_map(|end| &end.follow_ups);

        all.lines.extend(ids.map(|id| format!("- {}", plain(id))));
    }
    // a step that was never owed has nothing to miss
    if all.lines.is_empty()
        && all.checks.is_empty()
        && has_section(key)
        && state != Some(StepStatus::NotNeeded)
    {
        all.lines.push("Not recorded.".to_owned());
    }

    FinishedStep {
        key: name_of(key),
        label: key.label().to_owned(),
        state,
        reason: end.and_then(|step| step.reason.clone()),
        body: all.lines.join("\n"),
        images: all.images,
        links: all.links,
        checks: all.checks,
    }
}

/// Every step in order, with what the record says of it.
#[must_use]
pub fn summary(input: &Input) -> FinishedSummary {
    let end: Option<&End> = input.record.end.as_ref();
    let steps = StepKey::ALL
        .into_iter()
        .map(|key| {
            let name = name_of(key);
            let held = end.and_then(|end| end.steps.iter().find(|step| step.key == name));

            step(input, key, held)
        })
        .collect();

    FinishedSummary {
        ws: input.ws.clone(),
        title: end.and_then(|end| end.title.clone()),
        ended: ended(&input.record),
        at: ended_at(&input.record),
        facts: facts(&input.record, &input.tickets),
        cost: input.cost,
        steps,
        restart: input.restart.clone(),
        release: release(&input.record, input.releases.as_ref(), input.now),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{Input, shown, summary};

    #[rstest]
    #[case::out(&["/1"], 1000, Some((Some("v2"), 0)))]
    #[case::in_the_steps(&["/2"], 1000, Some((None, 1)))]
    #[case::after_the_tag_is_furthest_behind(&["/1", "/2", "/3"], 1000, Some((None, 0)))]
    #[case::one_pr_unaccounted_for(&["/1", "/9"], 1000, None)]
    #[case::waiting_beside_one_unaccounted_for(&["/2", "/9"], 1000, Some((None, 1)))]
    #[case::another_repo_failed(&["/2", "/lib"], 1000, Some((None, 2)))]
    #[case::not_in_the_read(&["/9"], 1000, None)]
    #[case::released_beside_one_with_no_link(&["/1", ""], 1000, None)]
    #[case::another_repo_failed_beside_one_after_the_tag(&["/3", "/lib"], 1000, Some((None, 2)))]
    #[case::old_read(&["/2"], 100_000_000, None)]
    fn the_release_of_a_record_is_that_of_the_pr_most_needing_a_look(
        #[case] urls: &[&str],
        #[case] now: u64,
        #[case] expected: Option<(Option<&str>, usize)>,
    ) {
        let layers: serde_json::Map<String, serde_json::Value> = urls
            .iter()
            .map(|url| {
                let repo = if *url == "/lib" { "lib" } else { "app" };
                let layer = serde_json::json!({ "repo": repo, "pr": { "number": 1, "url": (!url.is_empty()).then_some(url) } });
                (format!("app@{url}"), layer)
            })
            .collect();
        let merge = |url: &str, after: bool| serde_json::json!({ "pr": 1, "title": "t", "url": url, "at": 1, "afterSteps": after });
        let input: Input = serde_json::from_value(serde_json::json!({
            "ws": "w", "meta": "/m", "now": now, "record": { "layers": layers },
            "releases": { "at": 1000, "repos": [{
                "repo": "app", "staleAfterMs": 1, "latest": "v2",
                "pending": [merge("/3", true), merge("/2", false)], "last": [merge("/1", false)],
                "steps": [{ "kind": "merged", "state": "done" }]
            }, {
                "repo": "lib", "staleAfterMs": 1, "pending": [merge("/lib", false)],
                "steps": [{ "kind": "merged", "state": "done" }, { "kind": "ci", "state": "failed" }]
            }] }
        }))
        .expect("an input");

        let release = summary(&input).release;

        assert_eq!(
            release
                .as_ref()
                .map(|found| (found.released.as_deref(), found.steps.len())),
            expected
        );
    }

    #[test]
    fn what_shipped_reads_from_the_bottom_of_a_stack_up() {
        let input: Input = serde_json::from_value(serde_json::json!({
            "ws": "w", "meta": "/m", "record": { "layers": {
                "app@a-ui": { "repo": "app", "shipped": "The screen.", "pr": { "number": 4 } },
                "app@b-model": { "repo": "app", "shipped": "The model.", "pr": { "number": 3 } }
            } }
        }))
        .expect("an input");

        assert_eq!(
            summary(&input).facts.shipped.as_deref(),
            Some("The model.\n\nThe screen.")
        );
    }

    #[test]
    fn an_older_record_knows_only_its_repos() {
        let input: Input = serde_json::from_value(serde_json::json!({
            "ws": "w", "meta": "/m", "record": {
                "end": { "at": 1, "cause": "rm" },
                "layers": { "app@a": { "repo": "app", "pr": { "number": 3, "state": "open" } } }
            }
        }))
        .expect("an input");

        assert_eq!(
            summary(&input).facts,
            ob_proto::gui::FinishedFacts {
                repos: vec!["app".to_owned()],
                ..ob_proto::gui::FinishedFacts::default()
            }
        );
    }

    #[test]
    fn a_closed_pr_says_how_it_ended_before_an_open_one() {
        let input: Input = serde_json::from_value(serde_json::json!({
            "ws": "w", "meta": "/m", "record": { "layers": {
                "app@a": { "repo": "app", "pr": { "number": 3, "state": "open" } },
                "lib@b": { "repo": "lib", "pr": { "number": 4, "state": "closed", "by": "bo" } }
            } }
        }))
        .expect("an input");
        let facts = summary(&input).facts;

        assert_eq!(
            (facts.pr_state.as_deref(), facts.by.as_deref()),
            (Some("closed"), Some("bo"))
        );
    }

    #[test]
    fn a_follow_up_off_the_work_list_links_beside_the_pull_request() {
        let input: Input = serde_json::from_value(serde_json::json!({
            "ws": "w", "meta": "/m", "record": {
                "end": { "at": 1, "cause": "rm", "followUps": ["#9", "AB-1"] },
                "layers": { "app@a": { "repo": "app",
                    "pr": { "number": 3, "url": "https://example.com/o/app/pull/3" } } }
            }
        }))
        .expect("an input");
        let urls: Vec<_> = summary(&input)
            .facts
            .left
            .into_iter()
            .map(|left| left.url)
            .collect();

        assert_eq!(
            urls,
            [Some("https://example.com/o/app/issues/9".to_owned()), None]
        );
    }

    #[test]
    fn a_finding_open_on_one_layer_is_not_hidden_by_its_fix_on_another() {
        let layer = |disposition: &str| {
            serde_json::json!({ "repo": "app", "review": { "personas": [], "findings": [
                { "id": "f", "severity": "nit", "disposition": disposition }
            ] } })
        };
        let input: Input = serde_json::from_value(serde_json::json!({
            "ws": "w", "meta": "/m",
            "record": { "layers": { "app@a": layer("open"), "app@b": layer("fixed") } }
        }))
        .expect("an input");
        let facts = summary(&input).facts;

        assert_eq!((facts.left.len(), facts.decisions.len()), (1, 1));
    }

    #[test]
    fn a_check_names_its_layer_only_when_there_are_several() {
        let check = serde_json::json!({
            "command": "cargo test a_b.rs", "runs": 1, "reused": 0, "last": "killed", "lastReused": false, "at": 1
        });
        let layer = serde_json::json!({
            "repo": "app", "branch": "a", "updatedAt": 1, "checks": [check]
        });
        let shown = |layers: serde_json::Value| {
            let input: Input = serde_json::from_value(serde_json::json!({
                "ws": "w", "meta": "/m", "record": { "layers": layers }
            }))
            .expect("an input");

            summary(&input)
                .steps
                .into_iter()
                .flat_map(|step| step.checks)
                .map(|check| (check.layer, check.command))
                .collect::<Vec<_>>()
        };

        assert_eq!(
            (
                shown(serde_json::json!({ "app@fix_a": layer })),
                shown(serde_json::json!({ "app@fix_a": layer, "app@fix_b": layer }))
            ),
            (
                vec![(None, "cargo test a_b.rs".to_owned())],
                vec![
                    (Some("app@fix_a".to_owned()), "cargo test a_b.rs".to_owned()),
                    (Some("app@fix_b".to_owned()), "cargo test a_b.rs".to_owned())
                ]
            )
        );
    }

    #[rstest]
    #[case::image("a.md", "![x](u) !![y](v)", "[x](u) [y](v)")]
    #[case::html("a.md", "\\<IMG src=u>", "```\n\\<IMG src=u>\n```")]
    #[case::transcript("a.log", "# n\n", "```\n# n\n```")]
    #[case::fence_inside("a.txt", "```x", "````\n```x\n````")]
    fn captured_text_is_drawn_without_fetching_or_reflowing(
        #[case] file: &str,
        #[case] text: &str,
        #[case] want: &str,
    ) {
        assert_eq!(shown(file, text), want);
    }
}
