use ob_gui_api::Token;
use ob_proto::gui::{WorkLinkKind, WorkRow, WorkStatus, Worklist};
use ob_worklist::{age, key_of, row_priority};

use crate::lines::Span;
use crate::work_people::{frees_total, name_of, pr_state, review_word};
use crate::work_relations::{frees_most, waiting_on};
use crate::work_start::StartButton;
use crate::work_table::{LOWEST_PRIORITY, status_span};
use crate::worklist::{Row, row_key};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkDetail {
    pub key: String,
    pub lines: Vec<DetailLine>,
    pub link: Option<String>,
    pub start: Vec<StartButton>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailLine {
    pub span: Span,
    pub jump: Option<String>,
}

impl DetailLine {
    fn new(text: impl AsRef<str>, token: Token) -> Self {
        Self::from(Span::new(text.as_ref(), token))
    }
}

impl From<Span> for DetailLine {
    fn from(span: Span) -> Self {
        Self { span, jump: None }
    }
}

fn filled(value: Option<&String>) -> Option<&str> {
    value.map(String::as_str).filter(|value| !value.is_empty())
}

fn row_line(row: &WorkRow, text: &str) -> DetailLine {
    DetailLine {
        span: Span::new(format!("  {text}"), Token::Ink),
        jump: Some(row_key(row).to_owned()),
    }
}

fn blocker(list: &Worklist, key: &str) -> DetailLine {
    list.rows
        .iter()
        .find(|other| key_of(other) == key)
        .map_or_else(
            || {
                DetailLine::new(
                    format!("  {key} (not on the list, assumed open)"),
                    Token::Ink,
                )
            },
            |other| {
                row_line(
                    other,
                    &format!("{key} {} ({})", other.title, other.status.as_str()),
                )
            },
        )
}

fn placement(work: &WorkRow, lines: &mut Vec<DetailLine>) {
    let labels = if work.labels.is_empty() {
        "none".to_owned()
    } else {
        work.labels.join(", ")
    };
    lines.push(DetailLine::new(format!("labels: {labels}"), Token::Ink));
    if let Some(epic) = filled(work.epic.as_ref()) {
        let title =
            filled(work.epic_title.as_ref()).map_or_else(String::new, |title| format!(" {title}"));
        lines.push(DetailLine::new(format!("epic: {epic}{title}"), Token::Ink));
    }
    if let Some(above) =
        filled(work.parent.as_ref()).filter(|above| work.epic.as_deref() != Some(*above))
    {
        lines.push(DetailLine::new(format!("parent: {above}"), Token::Ink));
    }
}

fn waiting(list: &Worklist, work: &WorkRow, lines: &mut Vec<DetailLine>) {
    if matches!(work.status, WorkStatus::Done) {
        return;
    }
    let rows = waiting_on(list, &key_of(work));
    let unlisted = frees_total(work).saturating_sub(rows.len());
    if rows.is_empty() && unlisted == 0 {
        return;
    }
    lines.push(DetailLine::new(
        format!("waiting on it: {}", frees_total(work).max(rows.len())),
        Token::Ink,
    ));
    lines.extend(
        rows.into_iter()
            .map(|row| row_line(row, &format!("{} {}", key_of(row), row.title))),
    );
    if unlisted > 0 {
        lines.push(DetailLine::new(
            format!("  {unlisted} more not on this list"),
            Token::InkMuted,
        ));
    }
}

fn blocked_by(list: &Worklist, work: &WorkRow, lines: &mut Vec<DetailLine>) {
    if work.blocked_by.is_empty() {
        lines.push(DetailLine::new("blocked by: nothing", Token::Ink));
        return;
    }
    lines.push(DetailLine::new("blocked by:", Token::Ink));
    lines.extend(work.blocked_by.iter().map(|key| blocker(list, key)));
}

fn approvals(list: &Worklist, work: &WorkRow, now_ms: i64, lines: &mut Vec<DetailLine>) {
    let Some(pr) = work.pr.as_ref().filter(|pr| !pr.reviewers.is_empty()) else {
        return;
    };
    lines.push(DetailLine::new("approvals:", Token::Ink));
    for reviewer in &pr.reviewers {
        let (label, token) = review_word(reviewer.state);
        let when = reviewer
            .at
            .as_deref()
            .map(|at| age(at, now_ms))
            .filter(|when| !when.is_empty())
            .map_or_else(String::new, |when| format!(" {when}"));
        lines.push(DetailLine::new(
            format!(
                "  {}, {label}{when}",
                name_of(&list.viewers, &reviewer.login)
            ),
            token,
        ));
    }
}

fn comments(work: &WorkRow, lines: &mut Vec<DetailLine>) {
    let Some(pr) = work.pr.as_ref().filter(|pr| !pr.unresolved.is_empty()) else {
        return;
    };
    lines.push(DetailLine::new(
        format!("unresolved comments: {}", pr.unresolved.len()),
        Token::StatusAttention,
    ));
    for comment in &pr.unresolved {
        let line = comment
            .line
            .map_or_else(String::new, |line| format!(":{line}"));
        lines.push(DetailLine::new(
            format!("  {} {}{line}", comment.author, comment.path),
            Token::InkMuted,
        ));
        let words: Vec<&str> = comment.body.split_whitespace().collect();
        lines.push(DetailLine::new(
            format!("    {}", words.join(" ")),
            Token::Ink,
        ));
    }
}

fn origin(work: &WorkRow, lines: &mut Vec<DetailLine>) {
    let source = if work.url.contains("/issues/") {
        "GitHub issue"
    } else if work.url.contains("/browse/") {
        "Jira ticket"
    } else {
        "ticket"
    };
    let epic =
        filled(work.epic.as_ref()).map_or_else(String::new, |epic| format!(" in epic {epic}"));
    lines.push(DetailLine::new("where this comes from:", Token::Ink));
    lines.push(DetailLine::new(format!("  {source}{epic}"), Token::Ink));
    if let Some(pr) = &work.pr {
        let (label, token) = pr_state(pr);
        lines.push(DetailLine::new(
            format!("  PR #{}, {label}", pr.number),
            token,
        ));
    }
    for link in &work.links {
        let kind = match link.kind {
            WorkLinkKind::Pr => "PR",
            WorkLinkKind::Issue | WorkLinkKind::Unknown => "issue",
        };
        lines.push(DetailLine::new(
            format!("  same ticket as {kind} {}", link.id),
            Token::InkMuted,
        ));
    }
    for guess in &work.guesses {
        lines.push(DetailLine::new(
            format!("  blocker {} is a guess from \"{}\"", guess.id, guess.quote),
            Token::InkMuted,
        ));
    }
}

fn most_freeing(list: &Worklist, lines: &mut Vec<DetailLine>) {
    let rows = frees_most(list);
    if rows.is_empty() {
        return;
    }
    lines.push(DetailLine::new("frees the most work:", Token::Ink));
    lines.extend(rows.into_iter().map(|row| {
        row_line(
            row,
            &format!("{} {} frees {}", key_of(row), row.title, frees_total(row)),
        )
    }));
}

pub(crate) fn no_link(key: &str) -> String {
    format!("{key} has no link: set project-management.url in overbridge.yml")
}

pub(crate) fn detail(list: &Worklist, row: &Row<'_>, now_ms: i64) -> WorkDetail {
    let work = row.work;
    let key = key_of(work);
    let mut lines = vec![
        DetailLine::new(key.as_str(), Token::InkMuted),
        DetailLine::new(work.title.as_str(), Token::InkBright),
        DetailLine::from(status_span(row)),
    ];
    let priority = row_priority(work);
    if priority <= LOWEST_PRIORITY {
        lines.push(DetailLine::new(
            format!("priority: P{priority}"),
            Token::Ink,
        ));
    }
    if let Some(ranking) = &work.ranking {
        lines.push(DetailLine::new(
            format!("rank: {}   stream: s{}", ranking.rank, ranking.stream),
            Token::Ink,
        ));
        lines.push(DetailLine::new(
            format!("why: {}", ranking.reasons.join(", ")),
            Token::Ink,
        ));
    }
    placement(work, &mut lines);
    waiting(list, work, &mut lines);
    blocked_by(list, work, &mut lines);
    approvals(list, work, now_ms, &mut lines);
    comments(work, &mut lines);
    origin(work, &mut lines);
    most_freeing(list, &mut lines);
    let link = Some(work.url.clone()).filter(|url| !url.is_empty());
    if link.is_none() {
        lines.push(DetailLine::new(no_link(&key), Token::StatusAttention));
    }

    WorkDetail {
        key,
        lines,
        link,
        start: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::worklist::ready_of;

    const NOW: i64 = 1_767_571_200_000;

    fn listed(url: &str) -> Worklist {
        serde_json::from_value(serde_json::json!({
            "at": 0,
            "notes": [],
            "rows": [
                {
                    "repo": "app", "id": "1", "title": "first", "url": "", "status": "todo",
                    "labels": [], "blockedBy": [], "updatedAt": "",
                },
                {
                    "repo": "app", "id": "2", "title": "se\u{1b}cond", "url": url, "status": "todo",
                    "labels": ["bug", "gui"], "blockedBy": ["app#1", "app#7"], "parent": "app#5",
                    "epic": "app#4", "epicTitle": "Payouts", "priority": 1, "updatedAt": "",
                    "rank": 3, "ready": false, "stream": 2, "reasons": ["blocked", "priority p1"],
                    "silenced": false,
                },
            ],
        }))
        .expect("a worklist")
    }

    fn shown(list: &Worklist, index: usize) -> (Vec<String>, Option<String>) {
        let work = &list.rows[index];
        let detail = detail(
            list,
            &Row {
                work,
                ready: ready_of(work),
                viewers: &list.viewers,
            },
            NOW,
        );

        (
            detail
                .lines
                .into_iter()
                .map(|line| line.span.text)
                .collect(),
            detail.link,
        )
    }

    #[test]
    fn a_ticket_shows_where_it_stands_and_what_blocks_it() {
        let (lines, link) = shown(&listed("https://example.test/2"), 1);

        assert_eq!(
            lines,
            [
                "app#2",
                "second",
                "Blocked",
                "priority: P1",
                "rank: 3   stream: s2",
                "why: blocked, priority p1",
                "labels: bug, gui",
                "epic: app#4 Payouts",
                "parent: app#5",
                "blocked by:",
                "  app#1 first (todo)",
                "  app#7 (not on the list, assumed open)",
                "where this comes from:",
                "  ticket in epic app#4",
            ]
        );
        assert_eq!(link.as_deref(), Some("https://example.test/2"));
    }

    #[test]
    fn a_ticket_with_a_pr_shows_who_waits_on_it_and_what_is_open() {
        let list: Worklist = serde_json::from_value(serde_json::json!({
            "at": 0,
            "notes": [],
            "viewers": ["me"],
            "rows": [
                {
                    "repo": "app", "id": "1", "title": "first",
                    "url": "https://github.com/o/app/issues/1", "status": "todo",
                    "labels": [], "blockedBy": [], "updatedAt": "",
                    "frees": {"direct": 1, "total": 2},
                    "pr": {
                        "number": 9, "url": "", "state": "open", "checks": "failure",
                        "reviewers": [{"login": "me", "state": "approved", "at": "2026-01-02T00:00:00Z"}],
                        "unresolved": [{"author": "ann", "path": "a.rs", "line": 4, "body": "why\n  this"}],
                    },
                    "guesses": [{"id": "app#8", "quote": "after #8"}],
                },
                {
                    "repo": "app", "id": "2", "title": "second", "url": "", "status": "blocked",
                    "labels": [], "blockedBy": ["app#1"], "updatedAt": "",
                },
                {
                    "repo": "app", "id": "3", "title": "third", "url": "", "status": "blocked",
                    "labels": [], "blockedBy": ["app#2"], "updatedAt": "",
                },
            ],
        }))
        .expect("a worklist");

        let (lines, _) = shown(&list, 0);
        let from = lines
            .iter()
            .position(|line| line.starts_with("waiting on it"))
            .expect("a waiting section");

        assert_eq!(
            lines[from..],
            [
                "waiting on it: 2",
                "  app#2 second",
                "  app#3 third",
                "blocked by: nothing",
                "approvals:",
                "  You, approved 3d",
                "unresolved comments: 1",
                "  ann a.rs:4",
                "    why this",
                "where this comes from:",
                "  GitHub issue",
                "  PR #9, checks failed",
                "  blocker app#8 is a guess from \"after #8\"",
                "frees the most work:",
                "  app#1 first frees 2",
            ]
        );
    }

    #[test]
    fn done_work_waits_on_nothing_and_blocked_work_frees_nothing_yet() {
        let row = |id: &str, status: &str, blocked: &[&str], total: usize| {
            serde_json::json!({
                "repo": "app", "id": id, "title": id, "url": "", "status": status,
                "labels": [], "blockedBy": blocked, "updatedAt": "",
                "frees": {"direct": total, "total": total},
            })
        };
        let list: Worklist = serde_json::from_value(serde_json::json!({
            "at": 0,
            "notes": [],
            "rows": [
                row("1", "todo", &[], 1),
                row("2", "done", &["app#1"], 9),
                row("3", "blocked", &["app#1"], 8),
                row("4", "todo", &[], 5),
            ],
        }))
        .expect("a worklist");

        let (lines, _) = shown(&list, 0);
        let section = |head: &str, len: usize| {
            let from = lines
                .iter()
                .position(|line| line.starts_with(head))
                .expect("the section");

            lines[from..from + len].to_vec()
        };

        assert_eq!(
            section("waiting on it", 3),
            ["waiting on it: 1", "  app#3 3", "blocked by: nothing"]
        );
        assert_eq!(
            section("frees the most work", 3),
            [
                "frees the most work:",
                "  app#4 4 frees 5",
                "  app#1 1 frees 1",
            ]
        );

        let (lines, _) = shown(&list, 3);

        assert!(lines.contains(&"  5 more not on this list".to_owned()));
    }

    #[rstest]
    #[case::unranked_with_no_link(
        0,
        "app#1 has no link: set project-management.url in overbridge.yml"
    )]
    #[case::ranked_with_no_link(
        1,
        "app#2 has no link: set project-management.url in overbridge.yml"
    )]
    fn a_ticket_with_no_link_says_how_to_get_one(#[case] index: usize, #[case] hint: &str) {
        let (lines, link) = shown(&listed(""), index);

        assert_eq!(lines.last().map(String::as_str), Some(hint));
        assert_eq!(link, None);
    }
}
