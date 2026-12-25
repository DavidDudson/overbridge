use std::collections::{HashMap, HashSet};

use ob_proto::gui::PrChange;

use crate::prs::Row;

fn key(row: &Row) -> String {
    format!("{}#{}", row.row.repo, row.row.number).to_lowercase()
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

fn groups(rows: &[Row]) -> Vec<usize> {
    let mut parents: Vec<usize> = (0..rows.len()).collect();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let places: HashMap<String, usize> = rows.iter().map(key).zip(0..).collect();
    for (at, row) in rows.iter().enumerate() {
        for item in &row.items {
            let other = *seen.entry(item).or_insert(at);
            join(&mut parents, at, other);
        }
        for &other in row.after.iter().filter_map(|first| places.get(first)) {
            join(&mut parents, at, other);
        }
    }
    (0..rows.len()).map(|at| root(&parents, at)).collect()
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

fn listed(row: &Row) -> PrChange {
    PrChange {
        repo: row.row.repo.clone(),
        number: row.row.number,
        url: row.row.url.clone(),
        order: None,
        ci: row.row.ci.clone(),
        listed: true,
    }
}

fn include(
    entries: &mut Vec<(String, PrChange)>,
    wanted: &str,
    by_key: &HashMap<String, &Row>,
) -> bool {
    if entries.iter().any(|(name, _)| name == wanted) {
        return true;
    }
    let found = by_key.get(wanted).map(|row| listed(row));
    let Some(entry) = found.or_else(|| unlisted(wanted)) else {
        return false;
    };
    entries.push((wanted.to_owned(), entry));
    true
}

fn change_of(members: &[&Row], by_key: &HashMap<String, &Row>) -> Vec<PrChange> {
    let items: HashSet<&str> = members
        .iter()
        .flat_map(|row| &row.items)
        .map(String::as_str)
        .collect();
    let mut entries: Vec<(String, PrChange)> =
        members.iter().map(|row| (key(row), listed(row))).collect();
    let mut edges = Vec::new();
    for row in members {
        for first in row
            .after
            .iter()
            .filter(|first| !items.contains(first.as_str()))
        {
            if include(&mut entries, first, by_key) {
                edges.push((first.clone(), key(row)));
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
    let by_key: HashMap<String, &Row> = rows.iter().map(|row| (key(row), row)).collect();
    let groups = groups(rows);
    let mut members: HashMap<usize, Vec<&Row>> = HashMap::new();
    for (row, group) in rows.iter().zip(&groups) {
        members.entry(*group).or_default().push(row);
    }
    let built: HashMap<usize, Vec<PrChange>> = members
        .iter()
        .map(|(group, members)| (*group, change_of(members, &by_key)))
        .collect();
    groups
        .iter()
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
