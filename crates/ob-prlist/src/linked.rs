use serde_json::{Map, Value, json};

use crate::refs::insert_refs;

const ITEM_BATCH: usize = 30;
const TARGET_BATCH: usize = 60;
const MAX_TARGETS: usize = 300;

const CANDIDATE: &str = "url state number repository { nameWithOwner } body";

const DETAIL: &str = "url state number repository { nameWithOwner } body \
closingIssuesReferences(first: 10) { nodes { number repository { nameWithOwner } } } \
commits(last: 1) { nodes { commit { statusCheckRollup { state contexts(first: 50) { pageInfo { hasNextPage } nodes { \
__typename ... on CheckRun { name status conclusion detailsUrl } \
... on StatusContext { context state targetUrl } } } } } } }";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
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
    let number: i32 = number.parse().ok()?;
    Some((json!(owner), json!(name), u64::try_from(number).ok()?))
}

fn candidates_query(rows: &[Value], items: &[String], first: usize) -> Option<String> {
    let owners = owners_of(rows);
    let mut fields = Vec::new();
    for (at, item) in items.iter().enumerate().skip(first).take(ITEM_BATCH) {
        if !item.contains('#') {
            let search = json!(format!("is:pr is:open \"{item}\"{owners}"));
            fields.push(format!(
                " i{at}: search(query: {search}, type: ISSUE, first: 20) {{ nodes {{ ... on PullRequest {{ {CANDIDATE} }} }} }}"
            ));
        } else if let Some((owner, name, number)) = repository(item) {
            let timeline = format!(
                "timelineItems(last: 50, itemTypes: [CROSS_REFERENCED_EVENT]) {{ nodes {{ \
                 ... on CrossReferencedEvent {{ source {{ ... on PullRequest {{ {CANDIDATE} }} }} }} }} }}"
            );
            fields.push(format!(
                " i{at}: repository(owner: {owner}, name: {name}) {{ issueOrPullRequest(number: {number}) {{ \
                 ... on Issue {{ closedByPullRequestsReferences(first: 20) {{ nodes {{ {CANDIDATE} }} }} {timeline} }} \
                 ... on PullRequest {{ {timeline} }} }} }}"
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

fn details_query(targets: &[Target], first: usize) -> Option<String> {
    let mut fields = Vec::new();
    for (at, target) in targets.iter().enumerate().skip(first).take(TARGET_BATCH) {
        if let Some((owner, name, number)) = repository(&target.key) {
            fields.push(format!(
                " d{at}: repository(owner: {owner}, name: {name}) {{ issueOrPullRequest(number: {number}) {{ \
                 ... on PullRequest {{ {DETAIL} }} }} }}"
            ));
        }
    }
    (!fields.is_empty()).then(|| format!("query {{{} }}", fields.concat()))
}

fn state_of(node: &Value) -> Option<&str> {
    node.get("state").and_then(Value::as_str)
}

fn entry(target: &Target, node: &Value, checks: &ChecksOf<'_>) -> Option<Value> {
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
    let (ci, pending) = match state_of(node) {
        Some("OPEN") | None => checks(node),
        Some(done) => (done.to_lowercase(), Vec::new()),
    };
    let cut = node
        .pointer("/commits/nodes/0/commit/statusCheckRollup/contexts/pageInfo/hasNextPage")
        == Some(&Value::Bool(true));
    let mut out = json!({
        "repo": repo, "number": number, "url": url, "ci": ci,
        "items": items, "after": after,
    });
    if let Some(out) = out.as_object_mut() {
        if !pending.is_empty() {
            out.insert("pending".into(), pending.into());
        }
        if cut {
            out.insert("checksCut".into(), true.into());
        }
    }
    Some(out)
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

pub type ChecksOf<'a> = dyn Fn(&Value) -> (String, Vec<String>) + 'a;

fn wanted(node: &Value, closes: bool, item: &str, listed: &[String]) -> Option<(String, Value)> {
    let key = key_of(node).filter(|key| !listed.contains(key))?;
    let refs = refs_of(node);
    let named = closes || strings(&refs, "items").any(|named| named == item);
    (named && state_of(node) == Some("OPEN")).then_some((key, refs))
}

#[derive(Debug, Clone)]
pub struct Lookup {
    rows: Vec<Value>,
    listed: Vec<String>,
    items: Vec<String>,
    asked_items: usize,
    targets: Vec<Target>,
    asked_targets: usize,
    found: Vec<(Target, Value)>,
}

impl Lookup {
    #[must_use]
    pub fn new(rows: &[Value]) -> Self {
        let mut lookup = Self {
            rows: rows.to_vec(),
            listed: rows.iter().filter_map(key_of).collect(),
            items: items_of(rows),
            asked_items: 0,
            targets: Vec::new(),
            asked_targets: 0,
            found: Vec::new(),
        };
        for first in rows.iter().flat_map(|row| strings(row, "after")) {
            lookup.depend(first);
        }
        lookup
    }

    fn depend(&mut self, first: &str) {
        if first.contains('#')
            && !self.listed.iter().any(|key| key == first)
            && self.targets.len() < MAX_TARGETS
        {
            add(&mut self.targets, first.to_owned(), None);
        }
    }

    #[must_use]
    pub fn query(&self) -> Option<String> {
        if self.asked_items < self.items.len() {
            candidates_query(&self.rows, &self.items, self.asked_items)
                .or_else(|| Some("query { viewer { login } }".to_owned()))
        } else {
            details_query(&self.targets, self.asked_targets)
        }
    }

    pub fn read(&mut self, reply: &Value) {
        if self.asked_items < self.items.len() {
            self.read_candidates(reply);
        } else {
            self.read_details(reply);
        }
    }

    fn read_candidates(&mut self, reply: &Value) {
        let first = self.asked_items;
        self.asked_items = first.saturating_add(ITEM_BATCH);
        let mut candidates = Vec::new();
        let mut after = Vec::new();
        for (at, item) in self.items.iter().enumerate().skip(first).take(ITEM_BATCH) {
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
            let fresh = closing
                .chain(referencing)
                .filter_map(|(node, closes)| wanted(node, closes, item, &self.listed))
                .map(|(key, refs)| (key, refs, item.clone()));
            candidates.extend(fresh);
        }
        for (key, refs, item) in candidates {
            after.extend(strings(&refs, "after").map(str::to_owned));
            if self.targets.len() < MAX_TARGETS {
                add(&mut self.targets, key, Some(&item));
            }
        }
        for first in after {
            self.depend(&first);
        }
    }

    fn read_details(&mut self, reply: &Value) {
        let first = self.asked_targets;
        let end = self.targets.len().min(first.saturating_add(TARGET_BATCH));
        self.asked_targets = end;
        let mut after = Vec::new();
        for (at, target) in self.targets.iter().enumerate().take(end).skip(first) {
            if let Some(node) = reply.pointer(&format!("/data/d{at}/issueOrPullRequest")) {
                after.extend(strings(&refs_of(node), "after").map(str::to_owned));
                self.found.push((target.clone(), node.clone()));
            }
        }
        for first in after {
            self.depend(&first);
        }
    }

    pub fn attach(&self, rows: &mut [Value], checks: &ChecksOf<'_>) {
        let entries: Vec<Value> = self
            .found
            .iter()
            .filter_map(|(target, node)| entry(target, node, checks))
            .collect();
        for row in rows {
            let linked = related(row, &entries);
            if let Some(row) = row.as_object_mut().filter(|_| !linked.is_empty()) {
                row.insert("linked".into(), linked.into());
            }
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

    fn keys(lookup: &Lookup) -> Vec<&str> {
        lookup
            .targets
            .iter()
            .map(|target| target.key.as_str())
            .collect()
    }

    fn after_candidates(rows: &[Value], reply: &Value) -> Lookup {
        let mut lookup = Lookup::new(rows);
        lookup.read(reply);
        lookup
    }

    fn passed(_: &Value) -> (String, Vec<String>) {
        ("success".to_owned(), Vec::new())
    }

    #[rstest]
    #[case::references(pr("Acme/Web", 2, "OPEN", "Refs acme/api#9"), &["acme/db#4", "acme/web#2"])]
    #[case::only_mentions(pr("acme/web", 2, "OPEN", "see acme/api#9"), &["acme/db#4"])]
    #[case::closed(pr("acme/web", 2, "CLOSED", "Refs acme/api#9"), &["acme/db#4"])]
    #[case::already_listed(pr("acme/api", 1, "OPEN", "Refs #9"), &["acme/db#4"])]
    #[case::its_dependency(
        pr("acme/web", 2, "OPEN", "Refs acme/api#9\nDepends on #3"),
        &["acme/db#4", "acme/web#2", "acme/web#3"]
    )]
    fn open_prs_of_the_item_and_dependencies_are_wanted(
        #[case] source: Value,
        #[case] expect: &[&str],
    ) {
        assert_eq!(keys(&after_candidates(&rows(), &timeline(&source))), expect);
    }

    #[test]
    fn a_closing_pr_needs_no_body_line() {
        let reply = json!({ "data": { "i0": { "issueOrPullRequest": {
            "closedByPullRequestsReferences": { "nodes": [pr("acme/web", 2, "OPEN", "")] }
        } } } });

        assert!(keys(&after_candidates(&rows(), &reply)).contains(&"acme/web#2"));
    }

    #[test]
    fn a_jira_key_is_searched_under_the_listed_owners() {
        let query = Lookup::new(&[json!({ "repo": "acme/api", "items": ["ENG-7"] })]).query();

        assert!(
            query.is_some_and(|query| query.contains(r#""is:pr is:open \"ENG-7\" user:acme""#))
        );
    }

    #[test]
    fn rows_without_items_or_dependencies_ask_nothing() {
        let rows = [json!({ "repo": "acme/api", "number": 1 })];

        assert_eq!(Lookup::new(&rows).query(), None);
    }

    #[test]
    fn a_number_graphql_cannot_take_is_skipped() {
        let rows = [json!({ "repo": "acme/api", "after": ["acme/db#3000000000", "acme/db#4"] })];

        let query = Lookup::new(&rows).query().unwrap_or_default();

        assert!(!query.contains("3000000000"));
        assert!(query.contains("number: 4"));
    }

    #[test]
    fn items_past_one_batch_are_asked_next() {
        let items: Vec<String> = (1..=31)
            .map(|number| format!("acme/api#{number}"))
            .collect();
        let mut lookup = Lookup::new(&[json!({ "repo": "acme/api", "items": items })]);

        lookup.read(&Value::Null);

        assert!(lookup.query().is_some_and(|query| query.contains(" i30: ")));
    }

    #[test]
    fn a_dependency_chain_is_followed_and_a_merged_one_says_so() {
        let mut rows = vec![json!({ "repo": "acme/api", "number": 1, "after": ["acme/db#4"] })];
        let mut lookup = Lookup::new(&rows);

        lookup.read(&json!({ "data": { "d0": { "issueOrPullRequest":
            pr("acme/db", 4, "OPEN", "Depends on #3") } } }));
        lookup.read(&json!({ "data": { "d1": { "issueOrPullRequest":
            pr("acme/db", 3, "MERGED", "") } } }));
        lookup.attach(&mut rows, &passed);

        assert_eq!(lookup.query(), None);
        assert_eq!(rows[0]["linked"][0]["ci"], "success");
        assert_eq!(rows[0]["linked"][1]["ci"], "merged");
    }

    #[test]
    fn a_row_carries_the_linked_prs_of_its_change() {
        let mut rows = rows();
        rows.push(json!({ "repo": "acme/other", "number": 8 }));
        let web = pr("acme/web", 2, "OPEN", "Refs acme/api#9");
        let mut lookup = after_candidates(&rows, &timeline(&web));

        lookup.read(&json!({ "data": {
            "d0": { "issueOrPullRequest": {} },
            "d1": { "issueOrPullRequest": web }
        } }));
        lookup.attach(&mut rows, &passed);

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
