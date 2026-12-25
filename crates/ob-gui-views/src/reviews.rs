use ob_gui_api::Token;
use ob_proto::gui::{PrReviewEnv, PrRow};

use crate::lines::{Mark, Span, ViewLine};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Bucket {
    Ready,
    Reading,
    Author,
    Silenced,
}

impl Bucket {
    #[must_use]
    pub(crate) const fn title(self) -> &'static str {
        match self {
            Self::Ready => "Ready for you",
            Self::Reading => "Agent is reading",
            Self::Author => "Waiting on the author",
            Self::Silenced => "Silenced",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Sort {
    #[default]
    Status,
    Age,
    Name,
}

impl Sort {
    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Status => "by status",
            Self::Age => "by age",
            Self::Name => "a-z",
        }
    }

    #[must_use]
    pub(crate) const fn next(self) -> Self {
        match self {
            Self::Status => Self::Age,
            Self::Age => Self::Name,
            Self::Name => Self::Status,
        }
    }
}

fn pushed_since(env: &PrReviewEnv, pr: &PrRow) -> bool {
    matches!((&env.head, &pr.head), (Some(read), Some(now)) if read != now)
}

#[must_use]
pub(crate) fn bucket_of(pr: &PrRow) -> Bucket {
    if pr.silenced == Some(true) {
        return Bucket::Silenced;
    }
    let pushed = pr.review.as_ref().is_some_and(|env| pushed_since(env, pr));
    let sent = match &pr.review {
        Some(env) if matches!(env.status.as_str(), "queued" | "preparing") => {
            return Bucket::Reading;
        }
        Some(env) => matches!(env.status.as_str(), "posted" | "approved"),
        None => false,
    };

    if !pushed && (sent || pr.decision.as_deref() == Some("CHANGES_REQUESTED")) {
        Bucket::Author
    } else {
        Bucket::Ready
    }
}

fn health(pr: &PrRow) -> u8 {
    let decision = pr.decision.as_deref();

    if pr.mergeable.as_deref() == Some("CONFLICTING") {
        0
    } else if decision == Some("CHANGES_REQUESTED") {
        1
    } else if pr.ci.as_deref() == Some("failure") {
        2
    } else if pr.draft {
        4
    } else if pr.ci.as_deref() == Some("pending") || decision == Some("REVIEW_REQUIRED") {
        3
    } else {
        5
    }
}

#[must_use]
pub(crate) fn arranged(rows: &[PrRow], sort: Sort) -> Vec<(Bucket, &PrRow)> {
    let mut out: Vec<(Bucket, &PrRow)> = rows.iter().map(|pr| (bucket_of(pr), pr)).collect();
    out.sort_by(|(left_bucket, left), (right_bucket, right)| {
        let by_mode = match sort {
            Sort::Status => health(left).cmp(&health(right)),
            Sort::Age => left.updated_at.cmp(&right.updated_at),
            Sort::Name => std::cmp::Ordering::Equal,
        };

        left_bucket
            .cmp(right_bucket)
            .then(by_mode)
            .then_with(|| left.repo.cmp(&right.repo))
            .then(left.number.cmp(&right.number))
    });

    out
}

fn ci_span(pr: &PrRow) -> Option<Span> {
    let (text, token) = match pr.ci.as_deref()? {
        "success" => ("CI passed", Token::StatusDone),
        "failure" => ("CI failed", Token::StatusFailed),
        "pending" => ("CI running", Token::StatusRunning),
        _other => return None,
    };

    Some(Span::new(text, token))
}

fn merge_span(pr: &PrRow) -> Option<Span> {
    let state = pr.merge_state.as_deref();
    let (text, token) = if pr.mergeable.as_deref() == Some("CONFLICTING") || state == Some("DIRTY")
    {
        ("conflicting", Token::StatusFailed)
    } else if pr.draft {
        ("draft", Token::InkMuted)
    } else if state == Some("BEHIND") {
        ("behind base", Token::StatusAttention)
    } else if state == Some("BLOCKED") {
        ("blocked", Token::InkMuted)
    } else if pr.mergeable.as_deref() == Some("MERGEABLE") {
        ("mergeable", Token::InkMuted)
    } else {
        return None;
    };

    Some(Span::new(text, token))
}

fn counted(count: u64, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };

    format!("{count} {noun}{plural}")
}

fn details(pr: &PrRow) -> Vec<Span> {
    let mut out = vec![Span::new(pr.author.as_str(), Token::InkMuted)];
    out.extend(
        pr.via
            .as_ref()
            .map(|teams| Span::new(format!("via {teams}"), Token::InkMuted)),
    );
    out.extend(ci_span(pr));
    out.extend(merge_span(pr));
    out.extend(pr.bots.iter().flatten().map(|bot| {
        let note = bot
            .detail
            .as_ref()
            .map_or_else(String::new, |detail| format!(" {detail}"));

        Span::new(format!("{} {}{note}", bot.name, bot.state), Token::InkMuted)
    }));
    let threads = pr
        .human_threads
        .unwrap_or_default()
        .saturating_add(pr.bot_threads.unwrap_or_default());
    if threads > 0 {
        out.push(Span::new(counted(threads, "thread"), Token::InkMuted));
    }
    if let Some(env) = pr.review.as_ref().filter(|env| env.held > 0) {
        out.push(Span::new(
            format!("{} of {} findings kept", env.kept, env.held),
            Token::InkMuted,
        ));
    }

    out
}

#[must_use]
pub(crate) fn row_lines(pr: &PrRow, selected: bool) -> [ViewLine; 2] {
    let muted = pr.silenced == Some(true);
    let ink = |loud| if muted { Token::InkMuted } else { loud };
    let mut head = vec![Span::new(
        format!("  {}#{}", pr.repo, pr.number),
        Token::InkMuted,
    )];
    if muted {
        head.push(Span::mark(Mark::Silenced, Token::InkMuted));
    }
    head.push(Span::new(format!(" {}", pr.title), ink(Token::Ink)));
    let mut facts = Vec::new();
    for mut span in details(pr) {
        let gap = if facts.is_empty() { "    " } else { " · " };
        facts.push(Span::new(gap, Token::InkMuted));
        span.token = ink(span.token);
        facts.push(span);
    }

    [
        ViewLine {
            spans: head,
            selected,
        },
        ViewLine {
            spans: facts,
            selected,
        },
    ]
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn pr(number: u64) -> PrRow {
        serde_json::from_value(serde_json::json!({
            "repo": "app", "number": number, "title": "t", "url": "u", "author": "a",
            "draft": false, "updatedAt": "2026-01-01T00:00:00Z", "head": "h1"
        }))
        .expect("a row")
    }

    fn env(status: &str, head: &str) -> PrReviewEnv {
        PrReviewEnv {
            ws: "review-1".to_owned(),
            status: status.to_owned(),
            head: Some(head.to_owned()),
            at: None,
            kept: 0,
            held: 0,
        }
    }

    #[rstest]
    #[case::no_env(None, None, None, Bucket::Ready)]
    #[case::ready(Some(env("ready", "h1")), None, None, Bucket::Ready)]
    #[case::queued(Some(env("queued", "h1")), None, None, Bucket::Reading)]
    #[case::preparing(Some(env("preparing", "h1")), None, None, Bucket::Reading)]
    #[case::posted(Some(env("posted", "h1")), None, None, Bucket::Author)]
    #[case::approved(Some(env("approved", "h1")), None, None, Bucket::Author)]
    #[case::posted_then_pushed(Some(env("posted", "h0")), None, None, Bucket::Ready)]
    #[case::changes_asked(None, Some("CHANGES_REQUESTED"), None, Bucket::Author)]
    #[case::changes_asked_then_pushed(
        Some(env("posted", "h0")),
        Some("CHANGES_REQUESTED"),
        None,
        Bucket::Ready
    )]
    #[case::silenced(Some(env("preparing", "h1")), None, Some(true), Bucket::Silenced)]
    fn a_review_is_grouped_by_what_it_needs(
        #[case] review: Option<PrReviewEnv>,
        #[case] decision: Option<&str>,
        #[case] silenced: Option<bool>,
        #[case] expect: Bucket,
    ) {
        let row = PrRow {
            review,
            decision: decision.map(str::to_owned),
            silenced,
            ..pr(1)
        };

        assert_eq!(bucket_of(&row), expect);
    }

    #[rstest]
    #[case::status(Sort::Status, [3, 2, 1])]
    #[case::age(Sort::Age, [2, 1, 3])]
    #[case::name(Sort::Name, [1, 2, 3])]
    fn each_sort_orders_the_rows_of_a_group(#[case] sort: Sort, #[case] expect: [u64; 3]) {
        let rows = [
            PrRow {
                updated_at: "2026-01-02T00:00:00Z".to_owned(),
                ..pr(1)
            },
            PrRow {
                ci: Some("failure".to_owned()),
                ..pr(2)
            },
            PrRow {
                updated_at: "2026-01-03T00:00:00Z".to_owned(),
                mergeable: Some("CONFLICTING".to_owned()),
                ..pr(3)
            },
        ];
        let rows: Vec<PrRow> = rows.into_iter().rev().collect();

        let got: Vec<u64> = arranged(&rows, sort)
            .iter()
            .map(|(_, row)| row.number)
            .collect();

        assert_eq!(got, expect);
    }
}
