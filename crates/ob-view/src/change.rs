use std::collections::{HashMap, HashSet};

use ob_proto::gui::PrChange;
use serde::Deserialize;

use crate::prs::Row;

#[derive(Debug, Clone, Deserialize)]
pub struct Linked {
    repo: String,
    number: u64,
    url: String,
    #[serde(default)]
    ci: Option<String>,
    #[serde(default)]
    items: Vec<String>,
    #[serde(default)]
    after: Vec<String>,
}

struct Node<'a> {
    change: PrChange,
    items: &'a [String],
    after: &'a [String],
}

fn key(repo: &str, number: u64) -> String {
    format!("{repo}#{number}").to_lowercase()
}

fn key_of(node: &Node<'_>) -> String {
    key(&node.change.repo, node.change.number)
}

fn listed(row: &Row) -> Node<'_> {
    Node {
        change: PrChange {
            repo: row.row.repo.clone(),
            number: row.row.number,
            url: row.row.url.clone(),
            order: None,
            ci: row.row.ci.clone(),
            listed: true,
        },
        items: &row.items,
        after: &row.after,
    }
}

fn linked(pr: &Linked) -> Node<'_> {
    Node {
        change: PrChange {
            repo: pr.repo.clone(),
            number: pr.number,
            url: pr.url.clone(),
            order: None,
            ci: pr.ci.clone(),
            listed: false,
        },
        items: &pr.items,
        after: &pr.after,
    }
}

fn nodes(rows: &[Row]) -> Vec<Node<'_>> {
    let mut nodes: Vec<Node<'_>> = rows.iter().map(listed).collect();
    let mut seen: HashSet<String> = nodes.iter().map(key_of).collect();
    for pr in rows.iter().flat_map(|row| &row.linked) {
        if seen.insert(key(&pr.repo, pr.number)) {
            nodes.push(linked(pr));
        }
    }
    nodes
}

fn root(parents: &[usize], mut at: usize) -> usize {
    while let Some(&up) = parents.get(at) {
        if up == at {
            break;
        }
        at = up;
    }
    at
}

fn join(parents: &mut [usize], at: usize, other: usize) {
    let (mine, theirs) = (root(parents, at), root(parents, other));
    if let Some(slot) = parents.get_mut(mine) {
        *slot = theirs;
    }
}

fn groups(nodes: &[Node<'_>]) -> Vec<usize> {
    let mut parents: Vec<usize> = (0..nodes.len()).collect();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let places: HashMap<String, usize> = nodes.iter().map(key_of).zip(0..).collect();
    for (at, node) in nodes.iter().enumerate() {
        for item in node.items {
            let other = *seen.entry(item).or_insert(at);
            join(&mut parents, at, other);
        }
        for &other in node.after.iter().filter_map(|first| places.get(first)) {
            join(&mut parents, at, other);
        }
    }
    (0..nodes.len()).map(|at| root(&parents, at)).collect()
}

fn levels(edges: &[(String, String)]) -> HashMap<&str, u32> {
    let mut level: HashMap<&str, u32> = edges
        .iter()
        .flat_map(|(first, then)| [(first.as_str(), 1), (then.as_str(), 1)])
        .collect();
    for _ in 0..=level.len() {
        let mut moved = false;
        for (first, then) in edges {
            let next = level
                .get(first.as_str())
                .map_or(1, |at| at.saturating_add(1));
            if let Some(at) = level.get_mut(then.as_str()).filter(|at| **at < next) {
                *at = next;
                moved = true;
            }
        }
        if !moved {
            return level;
        }
    }
    HashMap::new()
}

fn unlisted(name: &str) -> Option<PrChange> {
    let (repo, number) = name.split_once('#')?;
    Some(PrChange {
        repo: repo.to_owned(),
        number: number.parse().ok()?,
        url: format!("https://github.com/{repo}/issues/{number}"),
        order: None,
        ci: None,
        listed: false,
    })
}

fn include(
    entries: &mut Vec<(String, PrChange)>,
    wanted: &str,
    by_key: &HashMap<String, &Node<'_>>,
) -> bool {
    if entries.iter().any(|(name, _)| name == wanted) {
        return true;
    }
    let found = by_key.get(wanted).map(|node| node.change.clone());
    let Some(entry) = found.or_else(|| unlisted(wanted)) else {
        return false;
    };
    entries.push((wanted.to_owned(), entry));
    true
}

fn change_of(members: &[&Node<'_>], by_key: &HashMap<String, &Node<'_>>) -> Vec<PrChange> {
    let items: HashSet<&str> = members
        .iter()
        .flat_map(|node| node.items)
        .map(String::as_str)
        .collect();
    let mut entries: Vec<(String, PrChange)> = members
        .iter()
        .map(|node| (key_of(node), node.change.clone()))
        .collect();
    let mut edges = Vec::new();
    for node in members {
        for first in node
            .after
            .iter()
            .filter(|first| !items.contains(first.as_str()))
        {
            if include(&mut entries, first, by_key) {
                edges.push((first.clone(), key_of(node)));
            }
        }
    }
    if entries.len() < 2 {
        return Vec::new();
    }

    let level = levels(&edges);
    let mut change: Vec<PrChange> = entries
        .into_iter()
        .map(|(name, mut entry)| {
            entry.order = level.get(name.as_str()).copied();
            entry
        })
        .collect();
    change.sort_by(|left, right| {
        let rank = |entry: &PrChange| entry.order.unwrap_or(u32::MAX);
        (rank(left), &left.repo, left.number).cmp(&(rank(right), &right.repo, right.number))
    });
    change
}

pub(crate) fn changes(rows: &[Row]) -> Vec<Vec<PrChange>> {
    let nodes = nodes(rows);
    let by_key: HashMap<String, &Node<'_>> =
        nodes.iter().map(|node| (key_of(node), node)).collect();
    let groups = groups(&nodes);
    let mut members: HashMap<usize, Vec<&Node<'_>>> = HashMap::new();
    for (node, group) in nodes.iter().zip(&groups) {
        members.entry(*group).or_default().push(node);
    }
    let built: HashMap<usize, Vec<PrChange>> = members
        .iter()
        .map(|(group, members)| (*group, change_of(members, &by_key)))
        .collect();
    groups
        .iter()
        .take(rows.len())
        .map(|group| built.get(group).cloned().unwrap_or_default())
        .collect()
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    type Given<'a> = (&'a str, &'a str, &'a str);

    fn rows(given: &[Given<'_>]) -> Vec<Row> {
        given
            .iter()
            .filter_map(|(repo, items, after)| {
                serde_json::from_value(json!({
                    "repo": repo, "number": 1, "title": "t", "url": repo, "author": "a",
                    "draft": false, "updatedAt": "", "ci": "success",
                    "items": items.split_whitespace().collect::<Vec<_>>(),
                    "after": after.split_whitespace().collect::<Vec<_>>()
                }))
                .ok()
            })
            .collect()
    }

    fn shown(change: &[PrChange]) -> Vec<(&str, Option<u32>, bool)> {
        change
            .iter()
            .map(|entry| (entry.repo.as_str(), entry.order, entry.listed))
            .collect()
    }

    #[test]
    fn a_linked_pr_joins_its_change_with_its_ci() {
        let mut given = rows(&[("o/web", "E-1", "o/api#2")]);
        let linked = json!([{
            "repo": "o/api", "number": 2, "url": "u", "ci": "failure", "items": ["E-1"]
        }]);
        for row in &mut given {
            row.linked = serde_json::from_value(linked.clone()).unwrap_or_default();
        }

        let built = changes(&given);

        let first = built.first().map_or_default(Vec::as_slice);
        assert_eq!(
            shown(first),
            [("o/api", Some(1), false), ("o/web", Some(2), true)]
        );
        assert_eq!(first[0].ci.as_deref(), Some("failure"));
        assert_eq!(built.len(), 1);
    }

    #[rstest]
    #[case::declared_order(
        &[("o/web", "o/x#9", "o/api#1"), ("o/api", "o/x#9", "")],
        &[("o/api", Some(1), true), ("o/web", Some(2), true)]
    )]
    #[case::nothing_declared(
        &[("o/web", "o/x#9", ""), ("o/api", "o/x#9", "")],
        &[("o/api", None, true), ("o/web", None, true)]
    )]
    #[case::a_cycle(
        &[("o/web", "o/x#9", "o/api#1"), ("o/api", "o/x#9", "o/web#1")],
        &[("o/api", None, true), ("o/web", None, true)]
    )]
    #[case::outside_the_list(
        &[("o/web", "", "o/api#1")],
        &[("o/api", Some(1), false), ("o/web", Some(2), true)]
    )]
    #[case::one_without_a_link(
        &[("o/web", "E-1", "o/api#1"), ("o/api", "E-1", ""), ("o/doc", "E-1", "")],
        &[("o/api", Some(1), true), ("o/web", Some(2), true), ("o/doc", None, true)]
    )]
    #[case::a_chain_without_an_item(
        &[("o/web", "", "o/api#1"), ("o/api", "", "o/db#1"), ("o/db", "", "")],
        &[("o/db", Some(1), true), ("o/api", Some(2), true), ("o/web", Some(3), true)]
    )]
    #[case::depended_on(
        &[("o/api", "", ""), ("o/web", "", "o/api#1")],
        &[("o/api", Some(1), true), ("o/web", Some(2), true)]
    )]
    #[case::different_items(&[("o/web", "E-1", ""), ("o/api", "E-2", "")], &[])]
    #[case::a_blocking_item(&[("o/web", "E-1", "E-1")], &[])]
    fn the_first_row_shows_its_change(
        #[case] given: &[Given<'_>],
        #[case] expect: &[(&str, Option<u32>, bool)],
    ) {
        let built = changes(&rows(given));

        assert_eq!(built.first().map_or_default(|change| shown(change)), expect);
    }
}
