//! The words of an armada's summary: its totals, then a row per ticket, live, finished or removed.

use ob_gui_api::Token;
use ob_proto::gui::{
    ArmadaSummary, ArmadaSummaryRow, ArmadaTotals, SummaryChecks, SummaryPr, SummarySteps,
};

use crate::armada_pane::{number_of, status_span};
use crate::cost_words;
use crate::key::plain;
use crate::lines::Span;
use crate::perf_fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryView {
    pub name: String,
    pub closed: bool,
    pub totals: Vec<Span>,
    pub rows: Vec<SummaryLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryPrLine {
    pub label: String,
    pub url: Option<String>,
    pub state: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryLine {
    pub number: String,
    pub title: String,
    pub state: Span,
    pub steps: Span,
    pub prs: Vec<SummaryPrLine>,
    pub checks: Span,
    pub tokens: String,
    pub took: String,
    /// Its CI and token totals.
    pub cost: String,
    /// What waits on the user; empty when nothing does.
    pub needs: String,
    pub workspace: Option<String>,
    /// Its workspace is gone.
    pub removed: bool,
    /// Its finished record can be opened.
    pub recorded: bool,
}

const NONE: &str = "\u{2014}";

fn figure(value: u64) -> f64 {
    serde_json::Number::from(value).as_f64().unwrap_or_default()
}

fn took(ms: Option<u64>) -> String {
    ms.map_or_else(|| NONE.to_owned(), |ms| perf_fmt::duration(figure(ms)))
}

fn steps(steps: Option<SummarySteps>) -> Span {
    match steps {
        None => Span::new(NONE, Token::InkMuted),
        Some(SummarySteps {
            done,
            total,
            failed: 0,
        }) => Span::new(format!("{done}/{total}"), Token::Ink),
        Some(SummarySteps {
            done,
            total,
            failed,
        }) => Span::new(
            format!("{done}/{total}, {failed} failed"),
            Token::StatusFailed,
        ),
    }
}

fn checks(checks: Option<SummaryChecks>) -> Span {
    match checks {
        None => Span::new(NONE, Token::InkMuted),
        Some(SummaryChecks { run, failed: 0 }) => Span::new(format!("{run} run"), Token::Ink),
        Some(SummaryChecks { run, failed }) => {
            Span::new(format!("{run} run, {failed} failed"), Token::StatusFailed)
        }
    }
}

/// Its state, then its CI, then its review.
fn pr_state(pr: &SummaryPr) -> Span {
    let (ci, token) = match (pr.failing.len(), pr.pending, pr.passed) {
        (0, 0, 0) => (None, Token::Ink),
        (0, 0, _) => (Some("CI passed".to_owned()), Token::Ink),
        (0, _, _) => (Some("CI running".to_owned()), Token::StatusRunning),
        (failing, ..) => (Some(format!("CI {failing} failing")), Token::StatusFailed),
    };
    let word = |text: &Option<String>| {
        text.as_deref()
            .map(|text| plain(&text.to_lowercase().replace('_', " ")))
    };
    let words: Vec<String> = [word(&pr.state), ci, word(&pr.review)]
        .into_iter()
        .flatten()
        .collect();

    Span::new(words.join(" \u{b7} "), token)
}

fn line(row: &ArmadaSummaryRow) -> SummaryLine {
    let id = row
        .key
        .rsplit_once('#')
        .map_or(row.key.as_str(), |(_, id)| id);

    SummaryLine {
        number: number_of(id),
        title: plain(&row.title),
        state: status_span(row.status),
        steps: steps(row.steps),
        prs: row
            .prs
            .iter()
            .map(|pr| SummaryPrLine {
                label: format!("#{}", pr.number),
                url: pr.url.clone(),
                state: pr_state(pr),
            })
            .collect(),
        checks: checks(row.checks),
        tokens: row.tokens.map_or_else(
            || NONE.to_owned(),
            |tokens| perf_fmt::tokens(figure(tokens)),
        ),
        took: took(row.took_ms),
        cost: cost_words::line(row.cost.as_ref()),
        needs: row.needs.as_deref().map_or_else(String::new, plain),
        workspace: row.workspace.clone(),
        removed: row.removed,
        recorded: row.recorded,
    }
}

fn totals(totals: &ArmadaTotals, tickets: usize) -> Vec<Span> {
    let alarm = |count: u64| {
        if count > 0 {
            Token::StatusFailed
        } else {
            Token::Ink
        }
    };

    vec![
        Span::new(format!("{tickets} tickets"), Token::InkBright),
        Span::new(
            format!("{} of {} steps", totals.steps.done, totals.steps.total),
            alarm(u64::from(totals.steps.failed)),
        ),
        Span::new(
            format!("PRs: {}, {} failing", totals.prs, totals.prs_failing),
            alarm(u64::from(totals.prs_failing)),
        ),
        Span::new(
            format!(
                "{} checks, {} failed",
                totals.checks.run, totals.checks.failed
            ),
            alarm(totals.checks.failed),
        ),
        Span::new(
            format!("{} tokens", perf_fmt::tokens(figure(totals.tokens))),
            Token::Ink,
        ),
        Span::new(format!("took {}", took(totals.took_ms)), Token::Ink),
        Span::new(cost_words::line(totals.cost.as_ref()), Token::Ink),
        Span::new(
            format!("needs you: {}", totals.needs),
            if totals.needs > 0 {
                Token::StatusAttention
            } else {
                Token::Ink
            },
        ),
    ]
}

pub(crate) fn view(summary: &ArmadaSummary) -> SummaryView {
    SummaryView {
        name: summary.name.clone(),
        closed: summary.closed_at.is_some(),
        totals: totals(&summary.totals, summary.rows.len()),
        rows: summary.rows.iter().map(line).collect(),
    }
}
