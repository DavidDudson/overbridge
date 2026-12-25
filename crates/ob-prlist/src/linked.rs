use serde_json::{Map, Value, json};

use crate::refs::insert_refs;

const MAX_ITEMS: usize = 30;
const MAX_TARGETS: usize = 60;

const CANDIDATE: &str = "url state number repository { nameWithOwner } body";

const DETAIL: &str = "url state number repository { nameWithOwner } body \
closingIssuesReferences(first: 10) { nodes { number repository { nameWithOwner } } } \
commits(last: 1) { nodes { commit { statusCheckRollup { state contexts(first: 50) { nodes { \
__typename ... on CheckRun { name status conclusion detailsUrl } \
... on StatusContext { context state targetUrl } } } } } } }";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    key: String,
    items: Vec<String>,
}

fn strings<'a>(row: &'a Value, field: &str) -> impl Iterator<Item = &'a str> {
    row.get(field)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

fn key_of(node: &Value) -> Option<String> {
    let repo = node
        .pointer("/repository/nameWithOwner")
        .or_else(|| node.get("repo"))?
        .as_str()?;
    let number = node.get("number")?.as_u64()?;
    Some(format!("{repo}#{number}").to_lowercase())
}

fn items_of(rows: &[Value]) -> Vec<String> {
    let mut items = Vec::new();
    for item in rows.iter().flat_map(|row| strings(row, "items")) {
        if !items.iter().any(|seen| seen == item) {
            items.push(item.to_owned());
        }
    }
    items.truncate(MAX_ITEMS);
    items
}

fn owners_of(rows: &[Value]) -> String {
    let mut owners: Vec<&str> = rows
        .iter()
        .filter_map(|row| row.get("repo")?.as_str()?.split_once('/'))
        .map(|(owner, _)| owner)
        .collect();
    owners.sort_unstable();
    owners.dedup();
    owners
        .iter()
        .map(|owner| [" user:", owner].concat())
        .collect()
}

fn repository(key: &str) -> Option<(Value, Value, u64)> {
    let (repo, number) = key.split_once('#')?;
    let (owner, name) = repo.split_once('/')?;
    Some((json!(owner), json!(name), number.parse().ok()?))
}

#[must_use]
pub fn candidates_query(rows: &[Value]) -> Option<String> {
    let owners = owners_of(rows);
    let mut fields = Vec::new();
    for (at, item) in items_of(rows).iter().enumerate() {
        if let Some((owner, name, number)) = repository(item) {
            let timeline = format!(
                "timelineItems(last: 50, itemTypes: [CROSS_REFERENCED_EVENT]) {{ nodes {{ \
                 ... on CrossReferencedEvent {{ source {{ ... on PullRequest {{ {CANDIDATE} }} }} }} }} }}"
            );
            fields.push(format!(
                " i{at}: repository(owner: {owner}, name: {name}) {{ issueOrPullRequest(number: {number}) {{ \
                 ... on Issue {{ closedByPullRequestsReferences(first: 20) {{ nodes {{ {CANDIDATE} }} }} {timeline} }} \
                 ... on PullRequest {{ {timeline} }} }} }}"
            ));
        } else {
            let search = json!(format!("is:pr is:open \"{item}\"{owners}"));
            fields.push(format!(
                " i{at}: search(query: {search}, type: ISSUE, first: 20) {{ nodes {{ ... on PullRequest {{ {CANDIDATE} }} }} }}"
            ));
        }
    }
    (!fields.is_empty()).then(|| format!("query {{{} }}", fields.concat()))
}

fn nodes<'a>(found: &'a Value, pointer: &str) -> impl Iterator<Item = &'a Value> {
    found
        .pointer(pointer)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn refs_of(node: &Value) -> Value {
    let mut out = Map::new();
    if let Some(found) = node.as_object() {
        insert_refs(&mut out, found);
    }
    Value::Object(out)
}

fn add(targets: &mut Vec<Target>, key: String, item: Option<&str>) {
    let at = targets.iter().position(|target| target.key == key);
    let at = at.unwrap_or_else(|| {
        targets.push(Target {
            key,
            items: Vec::new(),
        });
        targets.len().saturating_sub(1)
    });
    if let (Some(target), Some(item)) = (targets.get_mut(at), item)
        && !target.items.iter().any(|seen| seen == item)
    {
        target.items.push(item.to_owned());
    }
}

#[must_use]
pub fn targets(rows: &[Value], reply: &Value) -> Vec<Target> {
    let listed: Vec<String> = rows.iter().filter_map(key_of).collect();
    let mut targets = Vec::new();
    let mut after: Vec<String> = rows
        .iter()
        .flat_map(|row| strings(row, "after"))
        .map(str::to_owned)
        .collect();
    for (at, item) in items_of(rows).iter().enumerate() {
        let Some(found) = reply.pointer(&format!("/data/i{at}")) else {
            continue;
        };
        let closing = nodes(
            found,
            "/issueOrPullRequest/closedByPullRequestsReferences/nodes",
        )
        .map(|node| (node, true));
        let referencing = nodes(found, "/issueOrPullRequest/timelineItems/nodes")
            .filter_map(|event| event.get("source"))
            .chain(nodes(found, "/nodes"))
            .map(|node| (node, false));
        for (node, closes) in closing.chain(referencing) {
            let refs = refs_of(node);
            let open = node.get("state").and_then(Value::as_str) == Some("OPEN");
            let Some(key) = key_of(node).filter(|key| open && !listed.contains(key)) else {
                continue;
            };
            if closes || strings(&refs, "items").any(|named| named == item) {
                after.extend(strings(&refs, "after").map(str::to_owned));
                add(&mut targets, key, Some(item));
            }
        }
    }
    for first in after {
        if first.contains('#') && !listed.contains(&first) {
            add(&mut targets, first, None);
        }
    }
    targets.truncate(MAX_TARGETS);
    targets
}

#[must_use]
pub fn details_query(targets: &[Target]) -> Option<String> {
    let mut fields = Vec::new();
    for (at, target) in targets.iter().enumerate() {
        if let Some((owner, name, number)) = repository(&target.key) {
            fields.push(format!(
                " d{at}: repository(owner: {owner}, name: {name}) {{ issueOrPullRequest(number: {number}) {{ \
                 ... on PullRequest {{ {DETAIL} }} }} }}"
            ));
        }
    }
    (!fields.is_empty()).then(|| format!("query {{{} }}", fields.concat()))
}

fn entry(target: &Target, node: &Value, ci: &dyn Fn(&Value) -> String) -> Option<Value> {
    let repo = node.pointer("/repository/nameWithOwner")?.as_str()?;
    let number = node.get("number")?.as_u64()?;
    let url = node.get("url")?.as_str()?;
    let refs = refs_of(node);
    let mut items = target.items.clone();
    for item in strings(&refs, "items") {
        if !items.iter().any(|seen| seen == item) {
            items.push(item.to_owned());
        }
    }
    let after: Vec<&str> = strings(&refs, "after").collect();
    Some(json!({
        "repo": repo, "number": number, "url": url, "ci": ci(node),
        "items": items, "after": after,
    }))
}

fn related(row: &Value, entries: &[Value]) -> Vec<Value> {
    let items: Vec<&str> = strings(row, "items").collect();
    let mut wanted: Vec<&str> = strings(row, "after").collect();
    let mut out: Vec<&Value> = entries
        .iter()
        .filter(|entry| strings(entry, "items").any(|item| items.contains(&item)))
        .collect();
    wanted.extend(out.iter().flat_map(|entry| strings(entry, "after")));
    while let Some(first) = wanted.pop() {
        let found = entries
            .iter()
            .find(|entry| key_of(entry).is_some_and(|key| key == first));
        if let Some(found) = found.filter(|found| !out.contains(found)) {
            wanted.extend(strings(found, "after"));
            out.push(found);
        }
    }
    out.into_iter().cloned().collect()
}

pub fn attach_linked(
    rows: &mut [Value],
    targets: &[Target],
    reply: &Value,
    ci: &dyn Fn(&Value) -> String,
) {
    let entries: Vec<Value> = targets
        .iter()
        .enumerate()
        .filter_map(|(at, target)| {
            let node = reply.pointer(&format!("/data/d{at}/issueOrPullRequest"))?;
            entry(target, node, ci)
        })
        .collect();
    for row in rows {
        let linked = related(row, &entries);
        if let Some(row) = row.as_object_mut().filter(|_| !linked.is_empty()) {
            row.insert("linked".into(), linked.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    fn pr(repo: &str, number: u64, state: &str, body: &str) -> Value {
        json!({
            "repository": { "nameWithOwner": repo }, "number": number, "state": state,
            "url": format!("u/{repo}/{number}"), "body": body
        })
    }

    fn rows() -> Vec<Value> {
        vec![json!({
            "repo": "acme/api", "number": 1, "items": ["acme/api#9"], "after": ["acme/db#4"]
        })]
    }

    fn timeline(source: &Value) -> Value {
        json!({ "data": { "i0": { "issueOrPullRequest": {
            "timelineItems": { "nodes": [{ "source": source }] }
        } } } })
    }

    fn keys(targets: &[Target]) -> Vec<&str> {
        targets.iter().map(|target| target.key.as_str()).collect()
    }

    #[rstest]
    #[case::references(pr("Acme/Web", 2, "OPEN", "Refs acme/api#9"), &["acme/web#2", "acme/db#4"])]
    #[case::only_mentions(pr("acme/web", 2, "OPEN", "see acme/api#9"), &["acme/db#4"])]
    #[case::closed(pr("acme/web", 2, "CLOSED", "Refs acme/api#9"), &["acme/db#4"])]
    #[case::already_listed(pr("acme/api", 1, "OPEN", "Refs #9"), &["acme/db#4"])]
    #[case::its_dependency(
        pr("acme/web", 2, "OPEN", "Refs acme/api#9\nDepends on #3"),
        &["acme/web#2", "acme/db#4", "acme/web#3"]
    )]
    fn open_prs_of_the_item_and_dependencies_are_wanted(
        #[case] source: Value,
        #[case] expect: &[&str],
    ) {
        assert_eq!(keys(&targets(&rows(), &timeline(&source))), expect);
    }

    #[test]
    fn a_closing_pr_needs_no_body_line() {
        let reply = json!({ "data": { "i0": { "issueOrPullRequest": {
            "closedByPullRequestsReferences": { "nodes": [pr("acme/web", 2, "OPEN", "")] }
        } } } });

        assert_eq!(keys(&targets(&rows(), &reply))[0], "acme/web#2");
    }

    #[test]
    fn a_jira_key_is_searched_under_the_listed_owners() {
        let query = candidates_query(&[json!({ "repo": "acme/api", "items": ["ENG-7"] })]);

        assert!(
            query.is_some_and(|query| query.contains(r#""is:pr is:open \"ENG-7\" user:acme""#))
        );
    }

    #[test]
    fn rows_without_items_or_dependencies_ask_nothing() {
        let rows = [json!({ "repo": "acme/api", "number": 1 })];

        assert_eq!(candidates_query(&rows), None);
        assert_eq!(details_query(&targets(&rows, &Value::Null)), None);
    }

    #[test]
    fn a_row_carries_the_linked_prs_of_its_change() {
        let mut rows = rows();
        rows.push(json!({ "repo": "acme/other", "number": 8 }));
        let wanted = targets(
            &rows,
            &timeline(&pr("acme/web", 2, "OPEN", "Refs acme/api#9")),
        );
        let reply = json!({ "data": {
            "d0": { "issueOrPullRequest": pr("acme/web", 2, "OPEN", "Refs acme/api#9") },
            "d1": { "issueOrPullRequest": {} }
        } });

        attach_linked(&mut rows, &wanted, &reply, &|_| "success".to_owned());

        assert_eq!(
            rows[0]["linked"],
            json!([{
                "repo": "acme/web", "number": 2, "url": "u/acme/web/2", "ci": "success",
                "items": ["acme/api#9"], "after": []
            }])
        );
        assert_eq!(rows[1].get("linked"), None);
    }
}
