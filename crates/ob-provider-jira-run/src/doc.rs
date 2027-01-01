//! A raw Jira ticket as the reader's document.

use ob_proto::gui::{TicketComment, TicketDoc, TicketField, TicketLink};
use serde_json::Value;

use crate::adf;

fn text<'a>(raw: &'a Value, pointer: &str) -> Option<&'a str> {
    raw.pointer(pointer)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

fn owned(raw: &Value, pointer: &str) -> String {
    text(raw, pointer).unwrap_or_default().to_owned()
}

fn list<'a>(raw: &'a Value, pointer: &str) -> impl Iterator<Item = &'a Value> {
    raw.pointer(pointer)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn names(raw: &Value, pointer: &str) -> String {
    list(raw, pointer)
        .filter_map(|entry| entry.as_str().or_else(|| text(entry, "/name")))
        .collect::<Vec<_>>()
        .join(", ")
}

fn link(raw: &Value) -> Option<TicketLink> {
    Some(TicketLink {
        id: text(raw, "/key")?.to_owned(),
        repo: String::new(),
        title: owned(raw, "/fields/summary"),
        status: owned(raw, "/fields/status/name"),
    })
}

fn comment(raw: &Value) -> TicketComment {
    TicketComment {
        author: owned(raw, "/author/displayName"),
        at: owned(raw, "/created"),
        body: adf::markdown(raw.get("body")),
    }
}

fn fields(raw: &Value) -> Vec<TicketField> {
    [
        ("priority", owned(raw, "/fields/priority/name")),
        ("reporter", owned(raw, "/fields/reporter/displayName")),
        ("labels", names(raw, "/fields/labels")),
        ("components", names(raw, "/fields/components")),
        ("fix versions", names(raw, "/fields/fixVersions")),
        ("resolution", owned(raw, "/fields/resolution/name")),
        ("updated", owned(raw, "/fields/updated")),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_empty())
    .map(|(name, value)| TicketField {
        name: name.to_owned(),
        value,
    })
    .collect()
}

/// The document of `jira issue view <key> --raw`, none when `said` is no ticket.
#[must_use]
pub(crate) fn document(said: &str) -> Option<TicketDoc> {
    let raw: Value = serde_json::from_str(said).ok()?;
    let comments: Vec<TicketComment> = list(&raw, "/fields/comment/comments")
        .map(comment)
        .collect();
    let total = raw
        .pointer("/fields/comment/total")
        .and_then(Value::as_u64)
        .unwrap_or_default();

    Some(TicketDoc {
        id: text(&raw, "/key")?.to_owned(),
        repo: String::new(),
        kind: owned(&raw, "/fields/issuetype/name"),
        title: owned(&raw, "/fields/summary"),
        url: text(&raw, "/self")
            .and_then(|own| own.split_once("/rest/"))
            .map_or_default(|(base, _)| {
                crate::ticket::browse(base, text(&raw, "/key").unwrap_or_default())
            }),
        status: owned(&raw, "/fields/status/name"),
        assignees: text(&raw, "/fields/assignee/displayName")
            .map(str::to_owned)
            .into_iter()
            .collect(),
        fields: fields(&raw),
        description: adf::markdown(raw.pointer("/fields/description")),
        comment_count: total.max(u64::try_from(comments.len()).unwrap_or(u64::MAX)),
        comments,
        parent: raw.pointer("/fields/parent").and_then(link),
        children: list(&raw, "/fields/subtasks").filter_map(link).collect(),
    })
}

/// The tickets `jira issue list --raw` printed.
#[must_use]
pub(crate) fn links(said: &str) -> Vec<TicketLink> {
    serde_json::from_str::<Value>(said)
        .ok()
        .and_then(|raw| {
            raw.as_array()
                .map(|all| all.iter().filter_map(link).collect())
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_a_ticket_with_its_comments_and_relatives() {
        let said = json!({"key": "ENG-2", "self": "https://acme.test/rest/api/3/issue/9", "fields": {
            "summary": "Saved filters", "issuetype": {"name": "Story"}, "status": {"name": "To Do"},
            "assignee": {"displayName": "Sam"}, "priority": {"name": "High"}, "labels": ["gui"],
            "description": "Keep a filter.",
            "comment": {"total": 3, "comments": [{"author": {"displayName": "Ada"}, "created": "2026-12-01", "body": "Why?"}]},
            "parent": {"key": "ENG-1", "fields": {"summary": "Filtering", "status": {"name": "Done"}}},
            "subtasks": [{"key": "ENG-3", "fields": {"summary": "Store", "status": {"name": "To Do"}}}],
        }});

        let doc = document(&said.to_string()).unwrap_or_default();

        assert_eq!(
            (
                doc.id.as_str(),
                doc.kind.as_str(),
                doc.description.as_str(),
                doc.comment_count
            ),
            ("ENG-2", "Story", "Keep a filter.", 3)
        );
        assert_eq!(doc.url, "https://acme.test/browse/ENG-2");
        assert_eq!(doc.assignees, ["Sam"]);
        assert_eq!(doc.comments[0].body, "Why?");
        assert_eq!(
            doc.parent.map(|parent| parent.title),
            Some("Filtering".to_owned())
        );
        assert_eq!(doc.children[0].id, "ENG-3");
        assert_eq!(doc.fields[1].value, "gui");
    }

    #[test]
    fn a_reply_that_is_no_ticket_is_none() {
        assert_eq!(document("Error: not found"), None);
        assert_eq!(document("{}"), None);
        assert_eq!(links("{}"), []);
    }
}
