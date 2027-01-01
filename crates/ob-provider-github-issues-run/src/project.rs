//! A GitHub project as the reader's document: the initiative above its issues.

use ob_proto::gui::{TicketDoc, TicketField, TicketLink};
use serde_json::Value;

/// The GraphQL read of one project, by the words [`named`] found in its resource path.
#[must_use]
pub fn query(login: &str, number: u64) -> String {
    let login = Value::from(login);
    format!(
        "query{{repositoryOwner(login:{login}){{...on ProjectV2Owner{{projectV2(number:{number}){{title shortDescription readme url closed items(first:100){{totalCount nodes{{content{{__typename ...on Issue{{number title state repository{{nameWithOwner}}}} ...on PullRequest{{number title state repository{{nameWithOwner}}}} ...on DraftIssue{{title}}}}}}}}}}}}}} rateLimit{{cost remaining resetAt}}}}"
    )
}

/// The owner and number of `/users/<login>/projects/<n>` or `/orgs/<login>/projects/<n>`.
#[must_use]
pub fn named(path: &str) -> Option<(&str, u64)> {
    let mut parts = path.strip_prefix('/')?.split('/');
    match (
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next(),
    ) {
        ("users" | "orgs", login, "projects", number, None) if !login.is_empty() => {
            Some((login, number.parse().ok()?))
        }
        _ => None,
    }
}

fn owned(raw: &Value, pointer: &str) -> String {
    raw.pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// A draft has no issue to open, so its link has no id.
fn item(node: &Value) -> Option<TicketLink> {
    let content = node.get("content").filter(|content| !content.is_null())?;

    Some(TicketLink {
        id: content
            .get("number")
            .and_then(Value::as_u64)
            .map_or_default(|number| number.to_string()),
        repo: owned(content, "/repository/nameWithOwner"),
        title: owned(content, "/title"),
        status: owned(content, "/state"),
    })
}

/// How many items the reply holds.
fn listed(project: &Value) -> u64 {
    let nodes = project.pointer("/items/nodes").and_then(Value::as_array);
    u64::try_from(nodes.map_or(0, Vec::len)).unwrap_or(u64::MAX)
}

/// The document of a [`query`] reply, none when it holds no project.
#[must_use]
pub fn document(path: &str, reply: &Value) -> Option<TicketDoc> {
    let project = reply
        .pointer("/data/repositoryOwner/projectV2")
        .filter(|project| !project.is_null())?;
    let total = project
        .pointer("/items/totalCount")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let description = [
        owned(project, "/shortDescription"),
        owned(project, "/readme"),
    ]
    .into_iter()
    .filter(|text| !text.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n");

    Some(TicketDoc {
        id: path.to_owned(),
        kind: "Project".to_owned(),
        title: owned(project, "/title"),
        url: owned(project, "/url"),
        status: match project.get("closed").and_then(Value::as_bool) {
            Some(true) => "CLOSED",
            _ => "OPEN",
        }
        .to_owned(),
        fields: vec![TicketField {
            name: "items".to_owned(),
            value: match listed(project) {
                shown if shown < total => format!("{total}, first {shown} listed"),
                _ => total.to_string(),
            },
        }],
        description,
        children: project
            .pointer("/items/nodes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(item)
            .collect(),
        ..TicketDoc::default()
    })
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::user("/users/ada/projects/3", Some(("ada", 3)))]
    #[case::org("/orgs/acme/projects/12", Some(("acme", 12)))]
    #[case::other("/acme/repo/projects/12", None)]
    #[case::no_number("/orgs/acme/projects/x", None)]
    #[case::issue("3991", None)]
    fn names_a_project_by_its_path(#[case] path: &str, #[case] expected: Option<(&str, u64)>) {
        assert_eq!(named(path), expected);
    }

    #[test]
    fn the_query_quotes_the_login_and_balances_its_braces() {
        let query = query("a\"b", 3);

        assert!(query.contains(r#"login:"a\"b""#), "{query}");
        assert_eq!(query.matches('{').count(), query.matches('}').count());
    }

    #[test]
    fn a_project_lists_its_items_as_children() {
        let reply = json!({"data": {"repositoryOwner": {"projectV2": {
            "title": "Roadmap", "shortDescription": "Next.", "readme": "", "url": "https://github.com/users/ada/projects/3",
            "closed": false, "items": {"totalCount": 2, "nodes": [
                {"content": {"__typename": "Issue", "number": 7, "title": "Reader", "state": "OPEN",
                    "repository": {"nameWithOwner": "ada/app"}}},
                {"content": {"__typename": "DraftIssue", "title": "Idea"}}]}}}}});

        let doc = document("/users/ada/projects/3", &reply).unwrap_or_default();

        assert_eq!(
            (doc.title.as_str(), doc.description.as_str()),
            ("Roadmap", "Next.")
        );
        let ids: Vec<&str> = doc.children.iter().map(|child| child.id.as_str()).collect();
        assert_eq!(ids, ["7", ""]);
    }

    #[test]
    fn a_cut_item_list_says_how_many_it_holds() {
        let reply = json!({"data": {"repositoryOwner": {"projectV2": {
            "items": {"totalCount": 250, "nodes": [{"content": {"title": "Idea"}}]}}}}});

        let doc = document("/users/ada/projects/3", &reply).unwrap_or_default();

        assert_eq!(doc.fields[0].value, "250, first 1 listed");
    }
}
