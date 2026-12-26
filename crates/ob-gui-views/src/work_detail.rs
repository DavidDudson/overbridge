use ob_gui_api::Token;
use ob_proto::gui::{WorkRow, Worklist};
use ob_worklist::{key_of, row_priority};

use crate::lines::Span;
use crate::work_start::StartButton;
use crate::work_table::{LOWEST_PRIORITY, status_span};
use crate::worklist::Row;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkDetail {
    pub key: String,
    pub lines: Vec<Span>,
    pub link: Option<String>,
    pub start: Vec<StartButton>,
}

fn filled(value: Option<&String>) -> Option<&str> {
    value.map(String::as_str).filter(|value| !value.is_empty())
}

fn blocker(list: &Worklist, key: &str) -> String {
    list.rows
        .iter()
        .find(|other| key_of(other) == key)
        .map_or_else(
            || format!("  {key} (not on the list, assumed open)"),
            |other| format!("  {key} {} ({})", other.title, other.status.as_str()),
        )
}

fn placement(work: &WorkRow, lines: &mut Vec<Span>) {
    let labels = if work.labels.is_empty() {
        "none".to_owned()
    } else {
        work.labels.join(", ")
    };
    lines.push(Span::new(format!("labels: {labels}"), Token::Ink));
    if let Some(epic) = filled(work.epic.as_ref()) {
        let title =
            filled(work.epic_title.as_ref()).map_or_else(String::new, |title| format!(" {title}"));
        lines.push(Span::new(format!("epic: {epic}{title}"), Token::Ink));
    }
    if let Some(above) =
        filled(work.parent.as_ref()).filter(|above| work.epic.as_deref() != Some(*above))
    {
        lines.push(Span::new(format!("parent: {above}"), Token::Ink));
    }
}

pub(crate) fn no_link(key: &str) -> String {
    format!("{key} has no link: set project-management.url in overbridge.yml")
}

pub(crate) fn detail(list: &Worklist, row: &Row<'_>) -> WorkDetail {
    let work = row.work;
    let key = key_of(work);
    let mut lines = vec![
        Span::new(key.as_str(), Token::InkMuted),
        Span::new(work.title.as_str(), Token::InkBright),
        status_span(row),
    ];
    let priority = row_priority(work);
    if priority <= LOWEST_PRIORITY {
        lines.push(Span::new(format!("priority: P{priority}"), Token::Ink));
    }
    if let Some(ranking) = &work.ranking {
        lines.push(Span::new(
            format!("rank: {}   stream: s{}", ranking.rank, ranking.stream),
            Token::Ink,
        ));
        lines.push(Span::new(
            format!("why: {}", ranking.reasons.join(", ")),
            Token::Ink,
        ));
    }
    placement(work, &mut lines);
    if work.blocked_by.is_empty() {
        lines.push(Span::new("blocked by: nothing", Token::Ink));
    } else {
        lines.push(Span::new("blocked by:", Token::Ink));
        lines.extend(
            work.blocked_by
                .iter()
                .map(|key| Span::new(blocker(list, key), Token::Ink)),
        );
    }
    let link = Some(work.url.clone()).filter(|url| !url.is_empty());
    if link.is_none() {
        lines.push(Span::new(no_link(&key), Token::StatusAttention));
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
        );

        (
            detail.lines.into_iter().map(|line| line.text).collect(),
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
            ]
        );
        assert_eq!(link.as_deref(), Some("https://example.test/2"));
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
