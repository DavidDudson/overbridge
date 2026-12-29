//! The GUI PR lists, with the silences and review environments the TUI table shows.

use ob_proto::gui::{PrReviewEnv, PrRow, Prs, ReviewProgress};
use serde::Deserialize;

use crate::{Silence, change};

/// The inputs of `GET /view/prs/<kind>`; row fields beyond the model are ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub kind: String,
    pub at: u64,
    pub rows: Vec<Row>,
    #[serde(default)]
    pub silence: Silence,
    #[serde(default)]
    pub envs: Vec<Env>,
    #[serde(default, rename = "reviewEnv")]
    pub review_env: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Row {
    #[serde(flatten)]
    pub row: PrRow,
    #[serde(default, rename = "seenAt")]
    pub seen_at: Option<String>,
    #[serde(default)]
    pub items: Vec<String>,
    #[serde(default)]
    pub after: Vec<String>,
    #[serde(default)]
    pub linked: Vec<change::Linked>,
}

/// Workspace opened to review a PR, with its findings.
#[derive(Debug, Clone, Deserialize)]
pub struct Env {
    pub ws: String,
    pub slug: String,
    pub pr: u64,
    pub status: String,
    #[serde(default)]
    pub head: Option<String>,
    #[serde(default)]
    pub held: Option<Held>,
    #[serde(default)]
    pub progress: Option<ReviewProgress>,
}

/// `<meta>/review-held/<ws>.json`.
#[derive(Debug, Clone, Deserialize)]
pub struct Held {
    #[serde(default)]
    pub head: Option<String>,
    #[serde(default)]
    pub at: Option<String>,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Finding {
    pub severity: String,
    pub keep: bool,
}

/// A finding of another tier is not held.
const TIERS: [&str; 3] = ["change-requested", "nit", "future"];

fn review_of(env: &Env) -> PrReviewEnv {
    let held = env.held.as_ref();
    let findings = || {
        held.into_iter()
            .flat_map(|held| &held.findings)
            .filter(|found| TIERS.contains(&found.severity.as_str()))
    };
    let count = |num: usize| u64::try_from(num).unwrap_or(u64::MAX);

    PrReviewEnv {
        ws: env.ws.clone(),
        status: env.status.clone(),
        head: held
            .and_then(|held| held.head.clone())
            .or_else(|| env.head.clone()),
        at: held.and_then(|held| held.at.clone()),
        kept: count(findings().filter(|found| found.keep).count()),
        held: count(findings().count()),
        look: Some(count(
            findings()
                .filter(|found| found.severity == "change-requested")
                .count(),
        ))
        .filter(|look| *look > 0),
        progress: env
            .progress
            .filter(|_| !matches!(env.status.as_str(), "approved" | "posted")),
    }
}

#[must_use]
pub fn prs(input: Input) -> Prs {
    let Input {
        kind,
        at,
        rows,
        silence,
        envs,
        review_env,
    } = input;
    let reviews = kind == "reviews";
    let changed = if reviews {
        change::changes(&rows)
    } else {
        Vec::new()
    };
    let mut changed = changed.into_iter();
    let rows = rows
        .into_iter()
        .map(
            |Row {
                 mut row, seen_at, ..
             }| {
                row.change = changed.next().unwrap_or_default();
                let team = row.group.as_deref() == Some("team");

                row.silenced = silence
                    .silences(&row.url, team, seen_at.as_deref())
                    .then_some(true);
                row.review = envs
                    .iter()
                    .find(|env| {
                        reviews && env.slug.eq_ignore_ascii_case(&row.repo) && env.pr == row.number
                    })
                    .map(review_of);
                row
            },
        )
        .collect();

    let review_env = review_env.filter(|_| reviews);

    Prs {
        kind,
        at,
        rows,
        review_env,
        columns: Vec::new(),
        note: None,
    }
}
