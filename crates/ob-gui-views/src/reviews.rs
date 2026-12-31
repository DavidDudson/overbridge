use ob_gui_api::{HeaderChecks, Token};
use ob_proto::gui::{PrChange, PrReviewEnv, PrRow};

use crate::lines::{Mark, Span, ViewLine};
use crate::prs::{RowAct, Stage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bucket {
    Ready,
    Reading,
    Author,
    Silenced,
}

impl Bucket {
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Ready => "Ready to review",
            Self::Reading => "Agent reviewing",
            Self::Author => "Awaiting author",
            Self::Silenced => "Silenced",
        }
    }
}

/// The section a row is listed under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// A review asked of you, by what to do about it.
    Asked(Bucket),
    /// A PR of yours, by its stage.
    Yours(Stage),
}

impl Standing {
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Asked(bucket) => bucket.title(),
            Self::Yours(stage) => stage.title(),
        }
    }
}

/// One PR of the list, as a card draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrCard {
    pub url: String,
    /// `repo#number`.
    pub reference: String,
    /// The title line, with the decorator columns.
    pub head: Vec<Span>,
    pub facts: Vec<Span>,
    /// The merge order of its change, on the selected card only.
    pub change: Vec<ViewLine>,
    pub selected: bool,
    /// Its review workspace; on a PR of yours, the workspace on it.
    pub workspace: Option<String>,
    /// Its CI, on a PR of yours that the list names jobs for.
    pub checks: Option<HeaderChecks>,
    /// The check list was cut short, so `checks` never reads as complete.
    pub checks_cut: bool,
    pub standing: Standing,
    pub depth: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewSection {
    pub standing: Standing,
    /// Rows found, shown or folded.
    pub count: usize,
    pub open: bool,
    /// The cursor is on the folded head.
    pub ringed: bool,
    pub cards: Vec<PrCard>,
}

/// What a card's menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowChoice {
    Workspace,
    /// The workspace on a PR of yours.
    Home,
    Act(RowAct),
    Silence,
    Unsilence,
    Stack,
    Open,
    Refresh,
}

impl RowChoice {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Workspace => "Open review workspace",
            Self::Home => "Open workspace",
            Self::Act(act) => act.label(),
            Self::Silence => "Silence",
            Self::Unsilence => "Stop silencing",
            Self::Stack => "Expand or fold the stack",
            Self::Open => "Open on GitHub",
            Self::Refresh => "Refresh from GitHub",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Status,
    Age,
    Name,
}

impl Sort {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Status => "by status",
            Self::Age => "by age",
            Self::Name => "a-z",
        }
    }

    #[must_use]
    pub const fn next(self) -> Self {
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
        _ if pr.reapproval.is_some() => return Bucket::Ready,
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

fn ci_span(ci: Option<&str>) -> Option<Span> {
    let (text, token) = match ci? {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewTarget {
    pub repo: String,
    pub number: u64,
    pub order: Option<u32>,
    pub ci: Option<(String, Token)>,
    pub updated: String,
    pub since: Option<String>,
    /// The head commit of the listed PR; a comment is made on it.
    pub head: Option<String>,
}

pub(crate) fn targets(pr: &PrRow) -> Vec<ReviewTarget> {
    let target = |repo: &str, number, order, ci: Option<&str>| ReviewTarget {
        repo: repo.to_owned(),
        number,
        order,
        ci: ci_span(ci).map(|span| (span.text, span.token)),
        updated: pr.updated_at.clone(),
        since: pr
            .reapproval
            .as_ref()
            .filter(|_| number == pr.number && repo == pr.repo)
            .map(|found| found.commit.clone()),
        head: pr
            .head
            .clone()
            .filter(|_| number == pr.number && repo == pr.repo),
    };
    if pr.change.is_empty() {
        return vec![target(&pr.repo, pr.number, None, pr.ci.as_deref())];
    }
    let mut ordered: Vec<&PrChange> = pr.change.iter().collect();
    ordered.sort_by_key(|entry| entry.order.unwrap_or(u32::MAX));
    ordered
        .into_iter()
        .map(|entry| target(&entry.repo, entry.number, entry.order, entry.ci.as_deref()))
        .collect()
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
    out.extend(pr.reapproval.as_ref().map(|found| {
        let why = if found.dismissed {
            "your review was dismissed"
        } else {
            "pushed since you approved"
        };

        Span::new(format!("re-approve: {why}"), Token::StatusAttention)
    }));
    out.extend(ci_span(pr.ci.as_deref()));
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
    if let Some(progress) = pr.review.as_ref().and_then(|env| env.progress) {
        out.push(Span::new(
            format!("read by {} of {} reviewers", progress.done, progress.total),
            Token::InkMuted,
        ));
    }
    if let Some(look) = pr.review.as_ref().and_then(|env| env.look) {
        out.push(Span::new(
            format!("{look} must look"),
            Token::StatusAttention,
        ));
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

fn change_line(entry: &PrChange, current: &str) -> ViewLine {
    let place = entry
        .order
        .map_or_else(|| "-".to_owned(), |order| format!("{order}."));
    let mut spans = vec![Span::new(
        format!("      {place} {}#{}", entry.repo, entry.number),
        Token::Ink,
    )];
    let ci = entry.ci.as_deref();
    let other = match ci {
        Some("none") => Some("no CI"),
        Some(done @ ("merged" | "closed")) => Some(done),
        _ => None,
    };
    let other = other.map(|text| Span::new(text, Token::InkMuted));
    if let Some(mut ci) = ci_span(ci).or(other) {
        ci.text.insert_str(0, "  ");
        spans.push(ci);
    }
    if entry.url == current {
        spans.push(Span::new("  this PR", Token::InkMuted));
    } else if !entry.listed {
        spans.push(Span::new("  not in your reviews", Token::InkMuted));
    }

    ViewLine {
        spans,
        selected: true,
    }
}

pub(crate) fn change_lines(pr: &PrRow) -> Vec<ViewLine> {
    if pr.change.is_empty() {
        return Vec::new();
    }
    let heading = if pr.change.iter().all(|entry| entry.order.is_none()) {
        "    same change · order unknown"
    } else {
        "    merge order"
    };
    let mut lines = vec![ViewLine {
        selected: true,
        ..ViewLine::plain(heading, Token::InkMuted)
    }];
    lines.extend(pr.change.iter().map(|entry| change_line(entry, &pr.url)));
    lines
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use ob_proto::gui::Reapproval;

    use super::*;
    use ob_proto::gui::ReviewProgress;

    fn pr(number: u64) -> PrRow {
        serde_json::from_value(serde_json::json!({
            "repo": "app", "number": number, "title": "t", "url": "u", "author": "a",
            "draft": false, "updatedAt": "2026-01-01T00:00:00Z", "head": "h1"
        }))
        .expect("a row")
    }

    #[rstest]
    #[case::dropped(true, "re-approve: your review was dismissed")]
    #[case::pushed(false, "re-approve: pushed since you approved")]
    fn a_row_needing_approval_again_says_why_and_is_ready_for_you(
        #[case] dismissed: bool,
        #[case] why: &str,
    ) {
        let row = PrRow {
            review: Some(env("approved", "h1")),
            reapproval: Some(Reapproval {
                commit: "h0".to_owned(),
                dismissed,
            }),
            ..pr(1)
        };

        let [_, facts] = row_lines(&row, false);

        assert!(facts.spans.iter().any(|span| span.text == why));
        assert_eq!(bucket_of(&row), Bucket::Ready);
        assert_eq!(targets(&row)[0].since.as_deref(), Some("h0"));
    }

    fn env(status: &str, head: &str) -> PrReviewEnv {
        PrReviewEnv {
            ws: "review-1".to_owned(),
            status: status.to_owned(),
            head: Some(head.to_owned()),
            at: None,
            kept: 0,
            held: 0,
            look: None,
            progress: None,
        }
    }

    #[test]
    fn a_review_row_counts_what_must_be_looked_at_and_how_far_the_read_is() {
        let mut review = env("ready", "h1");
        review.look = Some(2);
        review.progress = Some(ReviewProgress { done: 3, total: 8 });
        let row = PrRow {
            review: Some(review),
            ..pr(1)
        };

        let line: String = row_lines(&row, false)
            .iter()
            .flat_map(|line| line.spans.iter().map(|span| span.text.as_str()))
            .collect();

        assert!(line.contains("2 must look"), "{line}");
        assert!(line.contains("read by 3 of 8 reviewers"), "{line}");
    }

    #[rstest]
    #[case::declared(
        Some(1),
        "    merge order",
        "      1. acme/api#1  CI failed  not in your reviews"
    )]
    #[case::undeclared(
        None,
        "    same change · order unknown",
        "      - acme/api#1  CI failed  not in your reviews"
    )]
    fn a_change_lists_its_prs(
        #[case] order: Option<u32>,
        #[case] heading: &str,
        #[case] line: &str,
    ) {
        let mut row = pr(2);
        row.change = vec![PrChange {
            repo: "acme/api".to_owned(),
            number: 1,
            url: "other".to_owned(),
            order,
            ci: Some("failure".to_owned()),
            listed: false,
        }];

        let lines: Vec<String> = change_lines(&row)
            .iter()
            .map(|line| line.spans.iter().map(|span| span.text.as_str()).collect())
            .collect();

        assert_eq!(lines, [heading, line]);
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
