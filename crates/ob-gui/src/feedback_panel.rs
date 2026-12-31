//! What the Feedback panel says: a row for each review finding, and the code a row is about.

use ob_gui_diff::{CodeRef, CommitRange};
use ob_proto::gui::{COMMITS_FROM_DEFAULT, Feedback, FeedbackItem, FeedbackState};

use crate::indicators::clean;
use crate::lucide::Lucide;

pub(crate) const NOTHING: &str = "No review feedback here yet.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) id: String,
    pub(crate) state: FeedbackState,
    pub(crate) title: String,
    /// File and line, severity, source and author.
    pub(crate) place: String,
    /// The category and the recommended outcome.
    pub(crate) advice: String,
    /// The commit it was found in, and the one that fixed it.
    pub(crate) commits: String,
    /// The problem, the solution and why it is not fixed; empty unless picked.
    pub(crate) said: Vec<String>,
    pub(crate) picked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Body {
    Said(&'static str),
    Listed(Vec<Row>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Panel {
    /// Beside the title; empty until the list is read.
    pub(crate) head: String,
    pub(crate) body: Body,
}

pub(crate) const fn shape(state: FeedbackState) -> Lucide {
    match state {
        FeedbackState::Fixed => Lucide::Check,
        FeedbackState::Skipped => Lucide::Minus,
        FeedbackState::Open | FeedbackState::Unknown => Lucide::Square,
    }
}

fn short(sha: &str) -> String {
    sha.chars().take(7).collect()
}

fn commits(item: &FeedbackItem) -> String {
    let origin = item
        .origin
        .as_deref()
        .map_or_else(|| "commit unknown".to_owned(), short);

    match (item.state, item.fix.as_deref()) {
        (FeedbackState::Fixed, Some(fix)) => format!("{origin} → {}", short(fix)),
        (FeedbackState::Fixed, None) => format!("{origin} → fixed, commit unknown"),
        (FeedbackState::Skipped, _) => format!("{origin} · skipped"),
        (FeedbackState::Open | FeedbackState::Unknown, _) => format!("{origin} · not fixed"),
    }
}

fn source(source: &str) -> &str {
    match source {
        "panel" => "Panel",
        "coderabbit" => "CodeRabbit",
        "coderabbit-cli" => "CodeRabbit CLI",
        "copilot" => "Copilot",
        "other-bot" => "Bot",
        "human" => "Person",
        other => other,
    }
}

fn advice(item: &FeedbackItem) -> String {
    [
        item.category.map(|category| category.as_str().to_owned()),
        item.recommend
            .map(|outcome| format!("recommend {}", outcome.as_str())),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

fn row(item: &FeedbackItem, picked: Option<&str>) -> Row {
    let open = picked == Some(item.id.as_str());
    let line = (item.line > 0).then(|| format!(":{}", item.line));
    let place = format!("{}{}", item.file, line.unwrap_or_default());
    let said = [
        Some(item.detail.clone()),
        item.reason.as_ref().map(|why| format!("Reason: {why}")),
    ];

    Row {
        id: item.id.clone(),
        state: item.state,
        title: clean(&item.summary),
        place: clean(&format!(
            "{place} · {} · {} · {}",
            item.severity,
            source(&item.source),
            item.reviewer
        )),
        advice: advice(item),
        commits: commits(item),
        said: said
            .into_iter()
            .flatten()
            .filter(|_| open)
            .flat_map(|text| text.lines().map(clean).collect::<Vec<_>>())
            .collect(),
        picked: open,
    }
}

pub(crate) fn panel(read: Option<&Feedback>, picked: Option<&str>) -> Panel {
    let Some(feedback) = read else {
        return Panel {
            head: String::new(),
            body: Body::Said("Loading"),
        };
    };
    if feedback.items.is_empty() {
        return Panel {
            head: String::new(),
            body: Body::Said(NOTHING),
        };
    }
    let open = feedback
        .items
        .iter()
        .filter(|item| item.state == FeedbackState::Open)
        .count();

    Panel {
        head: format!("{open} open of {}", feedback.items.len()),
        body: Body::Listed(
            feedback
                .items
                .iter()
                .map(|item| row(item, picked))
                .collect(),
        ),
    }
}

/// Where a finding shows in the diff: a fixed one between the commit it was found in and the fix, on the found
/// side; any other in the change up to the commit it was found in.
pub(crate) fn code(item: &FeedbackItem) -> (CodeRef, Option<CommitRange>) {
    let repo = item.repo.clone().unwrap_or_default();
    let fix = item
        .fix
        .as_ref()
        .filter(|_| item.state == FeedbackState::Fixed);
    let range = item.origin.as_ref().map(|origin| {
        let (from, to) = fix.map_or_else(
            || (COMMITS_FROM_DEFAULT.to_owned(), origin.clone()),
            |fix| (origin.clone(), fix.clone()),
        );

        CommitRange {
            repo: repo.clone(),
            from,
            to,
        }
    });
    // without its commit a line number would count in another diff
    let lines = range
        .as_ref()
        .and_then(|_| usize::try_from(item.line).ok())
        .filter(|&line| line > 0)
        .map(|line| line..=line);
    let code = CodeRef {
        repo,
        pr: None,
        path: item.file.clone(),
        old: fix.is_some() && range.is_some(),
        lines,
    };

    (code, range)
}

#[cfg(test)]
#[path = "feedback_panel_tests.rs"]
mod tests;
