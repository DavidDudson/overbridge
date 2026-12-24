//! `prsModel` of `src/gui-model.ts`, with the silences and review environments the TUI table shows.

use ob_proto::gui::{PrReviewEnv, PrRow, Prs};
use serde::Deserialize;

use crate::Silence;

/// The inputs of `GET /view/prs/<kind>`.
///
/// The list's kind (`prs` or `reviews`), when it was read, its rows, what silences them and the review environments. A
/// row field beyond the model's is read past, which is the projection `prsModel` does by hand.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub kind: String,
    pub at: u64,
    pub rows: Vec<Row>,
    #[serde(default)]
    pub silence: Silence,
    #[serde(default)]
    pub envs: Vec<Env>,
}

/// A cached row and when it was first seen.
#[derive(Debug, Clone, Deserialize)]
pub struct Row {
    #[serde(flatten)]
    pub row: PrRow,
    #[serde(default, rename = "seenAt")]
    pub seen_at: Option<String>,
}

/// A workspace opened to review a PR, with the findings it holds.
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
}

/// What a row reads of `<meta>/review-held/<ws>.json`.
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

/// The tiers a post knows; a finding of another is not held.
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
    }
}

/// A PR list as the GUI reads it.
#[must_use]
pub fn prs(input: Input) -> Prs {
    let Input {
        kind,
        at,
        rows,
        silence,
        envs,
    } = input;
    let reviews = kind == "reviews";
    let rows = rows
        .into_iter()
        .map(|Row { mut row, seen_at }| {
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
        })
        .collect();

    Prs { kind, at, rows }
}
