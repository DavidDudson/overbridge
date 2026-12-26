//! The receipts manifest: what a pull request has to prove, and the files that prove it. The rules here are the gate: an
//! entry with missing or weak evidence is a gap.

use ob_state::{BenchmarkFacts, ReceiptFacts};
use serde::Deserialize;

/// Runs each side of a benchmark needs.
const MIN_RUNS: usize = 3;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub receipts: Vec<Receipt>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Screenshot,
    Recording,
    Perf,
    Transcript,
    Diagram,
}

impl Kind {
    /// Shown in the PR body, not only in the artifact.
    pub(super) const fn inline(self) -> bool {
        matches!(self, Self::Screenshot | Self::Recording | Self::Perf)
    }
}

/// One thing to prove. Planned entries carry no files; capturing fills them in.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Receipt {
    pub id: String,
    pub title: String,
    pub kind: Kind,
    /// Existing behaviour changes, so a `before` is owed.
    #[serde(default)]
    pub changed: bool,
    pub before: Option<String>,
    pub after: Option<String>,
    /// The data size and build a benchmark ran on.
    pub setup: Option<String>,
    #[serde(default)]
    pub metrics: Vec<Metric>,
    pub chart: Option<String>,
    /// Why the user accepted shipping without this receipt.
    pub waived: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Better {
    Lower,
    Higher,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Metric {
    pub name: String,
    pub unit: String,
    pub better: Better,
    pub target: Option<f64>,
    pub before: Vec<f64>,
    pub after: Vec<f64>,
}

pub(crate) fn median(runs: &[f64]) -> Option<f64> {
    let mut sorted = runs.to_vec();
    sorted.sort_by(f64::total_cmp);
    let upper = sorted.get(sorted.len() / 2).copied()?;
    let lower = sorted.get(sorted.len().saturating_sub(1) / 2).copied()?;

    Some(f64::midpoint(lower, upper))
}

impl Metric {
    fn beats(&self, value: f64, than: f64) -> bool {
        match self.better {
            Better::Lower => value < than,
            Better::Higher => value > than,
        }
    }

    pub(super) fn improved(&self) -> bool {
        median(&self.after)
            .zip(median(&self.before))
            .is_some_and(|(after, before)| self.beats(after, before))
    }

    fn missed(&self) -> bool {
        self.target
            .zip(median(&self.after))
            .is_some_and(|(target, after)| self.beats(target, after))
    }

    const fn short(&self) -> bool {
        self.before.len() < MIN_RUNS || self.after.len() < MIN_RUNS
    }
}

impl Manifest {
    /// What the manifest owes and holds, for the workspace's step list.
    pub(super) fn facts(&self) -> ReceiptFacts {
        let count = |wanted: &dyn Fn(&Receipt) -> bool| {
            u32::try_from(self.receipts.iter().filter(|each| wanted(each)).count())
                .unwrap_or(u32::MAX)
        };
        let is_capture = |each: &Receipt| matches!(each.kind, Kind::Screenshot | Kind::Recording);

        ReceiptFacts {
            entries: count(&|_| true),
            captures: count(&is_capture),
            captured: count(&|each| {
                is_capture(each) && each.waived.is_none() && each.after.is_some()
            }),
            waived: count(&|each| is_capture(each) && each.waived.is_some()),
            benchmark: self.benchmark(),
            published_at: None,
        }
    }

    fn benchmark(&self) -> Option<BenchmarkFacts> {
        let owed: Vec<&Receipt> = self
            .receipts
            .iter()
            .filter(|each| each.kind == Kind::Perf)
            .collect();
        let first = owed.first()?;
        let active: Vec<&Metric> = owed
            .iter()
            .filter(|each| each.waived.is_none())
            .flat_map(|each| &each.metrics)
            .collect();
        let all = |runs: fn(&Metric) -> &[f64]| {
            !active.is_empty() && active.iter().all(|metric| runs(metric).len() >= MIN_RUNS)
        };

        Some(BenchmarkFacts {
            started: active.iter().any(|metric| !metric.before.is_empty()),
            before: all(|metric| &metric.before),
            after: all(|metric| &metric.after),
            baseline_at: None,
            waived: first
                .waived
                .clone()
                .filter(|_| owed.iter().all(|each| each.waived.is_some())),
        })
    }
}

pub(super) struct Contents<'doc> {
    pub receipt: &'doc Receipt,
    pub before: Option<Vec<u8>>,
    pub after: Vec<u8>,
}

pub(super) fn copies(all: &[Contents<'_>]) -> Vec<String> {
    let mut gaps = Vec::new();

    for (index, entry) in all.iter().enumerate() {
        let name = format!("{} {}", entry.receipt.id, entry.receipt.title);

        if entry.before.as_ref() == Some(&entry.after) {
            gaps.push(format!("{name}: `before` and `after` are identical"));
        }
        if let Some(first) = all
            .iter()
            .take(index)
            .find(|first| first.before == entry.before && first.after == entry.after)
        {
            gaps.push(format!(
                "{name}: uses the same files as {}",
                first.receipt.id
            ));
        }
    }

    gaps
}

impl Receipt {
    fn perf_gap(&self) -> Option<String> {
        if self.setup.as_deref().is_none_or(str::is_empty) {
            return Some("needs `setup`: the data size and build".to_owned());
        }
        if self.metrics.is_empty() {
            return Some("has no metrics".to_owned());
        }
        if let Some(metric) = self.metrics.iter().find(|metric| metric.short()) {
            return Some(format!(
                "{}: needs at least {MIN_RUNS} runs before and after",
                metric.name
            ));
        }
        if let Some(metric) = self.metrics.iter().find(|metric| metric.missed()) {
            return Some(format!("{}: misses its target", metric.name));
        }

        (!self.metrics.iter().any(Metric::improved)).then(|| "no metric improved".to_owned())
    }

    /// Why this receipt does not yet prove anything.
    pub(super) fn gap(&self) -> Option<String> {
        if self.waived.is_some() {
            return None;
        }
        if self.kind == Kind::Perf {
            return self.perf_gap();
        }
        if self.after.is_none() {
            return Some("has no `after` file".to_owned());
        }

        (self.changed && self.before.is_none())
            .then(|| "changes existing behaviour and has no `before` file".to_owned())
    }
}
