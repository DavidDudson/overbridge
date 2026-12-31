//! `--by ci`: the recorded CI jobs (`<meta>/ci-jobs/jobs.jsonl`) priced at list price and grouped.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::ci_prices::{RunnerRates, Visibility};
use crate::num::{num, to_f64, to_fixed};
use crate::report::{pad_end, pad_start};

/// What every output says the money is.
pub(crate) const BASIS: &str = "estimate at GitHub list price for standard runners, not an invoice";

/// The fields read of one recorded job attempt.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Job {
    ws: String,
    run: u64,
    workflow: String,
    name: String,
    labels: Vec<String>,
    started_ms: Option<u64>,
    ended_ms: Option<u64>,
    result: String,
    private: Option<bool>,
}

/// What the rows are grouped by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Group {
    #[default]
    Ws,
    Workflow,
    Job,
    Check,
}

impl Group {
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "ws" => Some(Self::Ws),
            "workflow" => Some(Self::Workflow),
            "job" => Some(Self::Job),
            "check" => Some(Self::Check),
            _ => None,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Ws => "ws",
            Self::Workflow => "workflow",
            Self::Job => "job",
            Self::Check => "check",
        }
    }

    fn key(self, job: &Job) -> String {
        match self {
            Self::Ws => job.ws.clone(),
            Self::Workflow => job.workflow.clone(),
            Self::Job => format!("{} / {}", job.workflow, job.name),
            Self::Check => category(&job.name)
                .or_else(|| category(&job.workflow))
                .unwrap_or("other")
                .to_owned(),
        }
    }
}

/// The words that name each check category, the more specific category first.
const CATEGORIES: [(&str, &[&str]); 4] = [
    ("typecheck", &["typecheck", "typechecks", "tsc"]),
    (
        "lint",
        &[
            "lint", "lints", "linter", "eslint", "clippy", "fmt", "format", "prettier",
        ],
    ),
    ("test", &["test", "tests", "spec", "specs", "e2e"]),
    ("build", &["build", "builds", "compile", "bundle"]),
];

fn category(name: &str) -> Option<&'static str> {
    let spaced = name
        .to_lowercase()
        .replace("type check", "typecheck")
        .replace("type-check", "typecheck");
    let words: BTreeSet<&str> = spaced
        .split(|sign: char| !sign.is_ascii_alphanumeric())
        .collect();

    CATEGORIES
        .iter()
        .find(|(_, names)| names.iter().any(|word| words.contains(word)))
        .map(|(category, _)| *category)
}

/// Which jobs count.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Filter<'a> {
    pub(crate) ws: Option<&'a str>,
    pub(crate) workflow: Option<&'a str>,
    pub(crate) job: Option<&'a str>,
    /// Epoch ms; a job that ended earlier is left out.
    pub(crate) since: f64,
}

impl Filter<'_> {
    fn keeps(&self, job: &Job, ended: u64) -> bool {
        let same =
            |want: Option<&str>, got: &str| want.is_none_or(|want| want.eq_ignore_ascii_case(got));

        self.ws.is_none_or(|ws| ws == job.ws)
            && same(self.workflow, &job.workflow)
            && same(self.job, &job.name)
            && to_f64(ended) >= self.since
    }
}

/// What one group's recorded jobs add up to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CiSpent {
    /// None when no job had a price.
    pub(crate) usd: Option<f64>,
    /// Job runtime; parallel jobs add up.
    pub(crate) ms: u64,
    pub(crate) not_priced: u64,
}

#[derive(Debug, Default)]
struct Tally {
    ms: u64,
    runs: BTreeSet<u64>,
    jobs: u64,
    billed_minutes: u64,
    vcpu_minutes: u64,
    usd: f64,
    not_priced: u64,
}

impl Tally {
    fn add(&mut self, job: &Job, took: Duration, rates: &RunnerRates) {
        let labels: Vec<&str> = job.labels.iter().map(String::as_str).collect();
        // an unrecorded visibility counts as private, the smaller runner
        let repo = if job.private == Some(false) {
            Visibility::Public
        } else {
            Visibility::Private
        };
        let cost = rates.job_cost(&labels, took, repo);

        self.runs.insert(job.run);
        self.ms = self
            .ms
            .saturating_add(u64::try_from(took.as_millis()).unwrap_or(u64::MAX));
        self.jobs = self.jobs.saturating_add(1);
        self.billed_minutes = self
            .billed_minutes
            .saturating_add(u64::from(cost.billed_minutes));
        match cost.estimate {
            Some(estimate) => {
                self.vcpu_minutes = self.vcpu_minutes.saturating_add(estimate.vcpu_minutes);
                self.usd += estimate.usd;
            }
            None => self.not_priced = self.not_priced.saturating_add(1),
        }
    }

    fn to_json(&self) -> Map<String, Value> {
        let count = |value: u64| num(to_f64(value));
        let runs = u64::try_from(self.runs.len()).unwrap_or(u64::MAX);

        [
            ("runs", count(runs)),
            ("jobs", count(self.jobs)),
            ("billedMinutes", count(self.billed_minutes)),
            ("vcpuMinutes", count(self.vcpu_minutes)),
            // float sums of thousandths leave noise past the cent's hundredth
            ("usd", num((self.usd * 10_000.0).round() / 10_000.0)),
            ("notPriced", count(self.not_priced)),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
    }

    fn line(&self, key: &str, width: usize) -> String {
        let cells = [
            self.runs.len().to_string(),
            self.jobs.to_string(),
            self.billed_minutes.to_string(),
            self.vcpu_minutes.to_string(),
            format!("${}", to_fixed(self.usd, 3)),
            self.not_priced.to_string(),
        ];

        cells.iter().fold(pad_end(key, width), |line, cell| {
            format!("{line}  {}", pad_start(cell, 10))
        })
    }
}

/// The grouped jobs, the dearest group first, and their total.
#[derive(Debug)]
pub(crate) struct Report {
    group: Group,
    rows: Vec<(String, Tally)>,
    total: Tally,
}

/// Folds the job lines. A skipped job, or one that never started or ended, cost nothing and is left out.
#[must_use]
pub(crate) fn report(
    lines: &[u8],
    rates: &RunnerRates,
    filter: Filter<'_>,
    group: Group,
) -> Report {
    let mut rows: BTreeMap<String, Tally> = BTreeMap::new();
    let mut total = Tally::default();
    let jobs = lines
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<Job>(line).ok());

    for job in jobs {
        let (Some(started), Some(ended)) = (job.started_ms, job.ended_ms) else {
            continue;
        };
        if job.result == "skipped" || !filter.keeps(&job, ended) {
            continue;
        }
        let took = Duration::from_millis(ended.saturating_sub(started));
        total.add(&job, took, rates);
        rows.entry(group.key(&job))
            .or_default()
            .add(&job, took, rates);
    }
    let mut rows: Vec<(String, Tally)> = rows.into_iter().collect();
    rows.sort_by(|(_, first), (_, second)| {
        second
            .usd
            .total_cmp(&first.usd)
            .then_with(|| second.billed_minutes.cmp(&first.billed_minutes))
    });

    Report { group, rows, total }
}

impl Report {
    /// Each group's money and runtime, for a view that adds them to something else.
    pub(crate) fn spent(&self) -> BTreeMap<String, CiSpent> {
        self.rows
            .iter()
            .map(|(key, tally)| {
                let spent = CiSpent {
                    usd: (tally.jobs > tally.not_priced).then_some(tally.usd),
                    ms: tally.ms,
                    not_priced: tally.not_priced,
                };
                (key.clone(), spent)
            })
            .collect()
    }

    pub(crate) fn to_json(&self) -> Value {
        let rows: Vec<Value> = self
            .rows
            .iter()
            .map(|(key, tally)| {
                let mut row = tally.to_json();
                row.insert("key".to_owned(), Value::String(key.clone()));
                Value::Object(row)
            })
            .collect();

        json!({
            "basis": BASIS,
            "group": self.group.name(),
            "rows": rows,
            "total": self.total.to_json(),
        })
    }

    pub(crate) fn lines(&self) -> Vec<String> {
        if self.rows.is_empty() {
            return vec!["no CI jobs recorded for this selection".to_owned()];
        }
        let width = self
            .rows
            .iter()
            .map(|(key, _)| key.chars().count())
            .chain([self.group.name().len(), "total".len()])
            .max()
            .unwrap_or_default();
        let head = [
            "runs",
            "jobs",
            "billed min",
            "vCPU min",
            "est. USD",
            "not priced",
        ]
        .iter()
        .fold(pad_end(self.group.name(), width), |line, cell| {
            format!("{line}  {}", pad_start(cell, 10))
        });

        [format!("CI cost: {BASIS}"), head]
            .into_iter()
            .chain(self.rows.iter().map(|(key, tally)| tally.line(key, width)))
            .chain([self.total.line("total", width)])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::{Filter, Group, category, report};
    use crate::ci_prices::RunnerRates;

    #[rstest]
    #[case("Lint (eslint)", Some("lint"))]
    #[case("cargo clippy", Some("lint"))]
    #[case("Type check", Some("typecheck"))]
    #[case("unit-tests (ubuntu)", Some("test"))]
    #[case("e2e", Some("test"))]
    #[case("build / linux", Some("build"))]
    #[case("latest-attest", None)]
    #[case("deploy", None)]
    fn a_job_name_names_its_check(#[case] name: &str, #[case] want: Option<&str>) {
        assert_eq!(category(name), want);
    }

    fn line((ws, run): (&str, u64), name: &str, label: &str, minutes: u64, result: &str) -> String {
        let row = json!({
            "ws": ws, "run": run, "workflow": "CI", "name": name, "labels": [label],
            "startedMs": 1_000, "endedMs": minutes.saturating_mul(60_000).saturating_add(1_000),
            "result": result,
        });
        format!("{row}\n")
    }

    fn jobs() -> String {
        [
            line(("a", 1), "lint", "ubuntu-latest", 2, "success"),
            line(("a", 1), "test", "ubuntu-latest", 10, "failure"),
            line(("b", 2), "test", "big-box", 5, "success"),
            line(("b", 2), "docs", "ubuntu-latest", 1, "skipped"),
        ]
        .concat()
    }

    fn folded(filter: Filter<'_>, group: Group) -> serde_json::Value {
        report(jobs().as_bytes(), &RunnerRates::default(), filter, group).to_json()
    }

    #[test]
    fn groups_are_priced_dearest_first_and_unpriced_jobs_counted() {
        let got = folded(Filter::default(), Group::Check);

        assert_eq!(
            got["rows"],
            json!([
                {"key": "test", "runs": 2, "jobs": 2, "billedMinutes": 15, "vcpuMinutes": 20,
                 "usd": 0.06, "notPriced": 1},
                {"key": "lint", "runs": 1, "jobs": 1, "billedMinutes": 2, "vcpuMinutes": 4,
                 "usd": 0.012, "notPriced": 0},
            ])
        );
        assert_eq!(
            got["total"],
            json!({"runs": 2, "jobs": 3, "billedMinutes": 17, "vcpuMinutes": 24,
                   "usd": 0.072, "notPriced": 1})
        );
    }

    #[rstest]
    #[case::ws(Filter { ws: Some("b"), ..Filter::default() }, 5)]
    #[case::workflow(Filter { workflow: Some("ci"), ..Filter::default() }, 17)]
    #[case::other_workflow(Filter { workflow: Some("release"), ..Filter::default() }, 0)]
    #[case::job(Filter { job: Some("test"), ..Filter::default() }, 15)]
    #[case::window(Filter { since: 200_000.0, ..Filter::default() }, 15)]
    fn a_filter_narrows_the_jobs(#[case] filter: Filter<'_>, #[case] minutes: u64) {
        assert_eq!(folded(filter, Group::Ws)["total"]["billedMinutes"], minutes);
    }

    #[test]
    fn the_table_says_the_money_is_a_list_price_estimate() {
        let lines = report(
            jobs().as_bytes(),
            &RunnerRates::default(),
            Filter::default(),
            Group::Job,
        )
        .lines();

        assert_eq!(
            lines[0],
            "CI cost: estimate at GitHub list price for standard runners, not an invoice"
        );
        assert!(lines[2].starts_with("CI / test"), "{}", lines[2]);
    }
}
