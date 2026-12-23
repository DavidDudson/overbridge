//! Folding a group down to its first card, so a long group takes one card of the list.

use std::collections::BTreeMap;

use crate::entry::Entry;
use crate::lane::group_key;

/// The list after the folds, how many cards each group has, and the folded groups that grew and so open again.
#[derive(Debug, Clone, PartialEq)]
pub struct Folded {
    pub list: Vec<Entry>,
    pub counts: BTreeMap<String, usize>,
    pub grown: Vec<String>,
}

/// `list` with each folded group cut to its first card and `keep`.
///
/// `folds` maps a group key to the cards it had when folded; `keep` is the pane's own tab, so the list never loses its place.
/// The first card records how many it hides. A group with more cards than when it was folded stays open, and is named in
/// `grown`.
#[must_use]
pub fn fold_entries(list: &[Entry], folds: &BTreeMap<String, usize>, keep: Option<&str>) -> Folded {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();

    for key in list.iter().filter_map(group_key) {
        let count = counts.entry(key.to_owned()).or_default();

        *count = count.saturating_add(1);
    }

    let grown: Vec<String> = folds
        .iter()
        .filter(|(key, was)| counts.get(*key).is_some_and(|now| now > *was))
        .map(|(key, _)| key.clone())
        .collect();
    let mut out: Vec<Entry> = Vec::with_capacity(list.len());
    let mut firsts: BTreeMap<&str, usize> = BTreeMap::new();

    for entry in list {
        let Some(key) = group_key(entry) else {
            out.push(entry.clone());
            continue;
        };
        let folded = folds.contains_key(key) && !grown.iter().any(|name| name == key);

        match firsts.get(key) {
            Some(first) if folded && keep != Some(entry.tab.as_str()) => {
                if let Some(head) = out.get_mut(*first) {
                    head.folded = head.folded.saturating_add(1);
                }
            }
            Some(_) | None => {
                firsts.entry(key).or_insert(out.len());
                out.push(entry.clone());
            }
        }
    }

    Folded {
        list: out,
        counts,
        grown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::Section;

    fn working(tab: &str) -> Entry {
        Entry {
            tab: tab.to_owned(),
            section: Section::Workspaces,
            state: Some(ob_proto::agent::AgentState::Busy),
            ..Entry::default()
        }
    }

    fn tabs(folded: &Folded) -> Vec<(&str, usize)> {
        folded
            .list
            .iter()
            .map(|entry| (entry.tab.as_str(), entry.folded))
            .collect()
    }

    #[test]
    fn a_folded_group_keeps_its_first_card_and_the_selected_one() {
        let list = [working("a"), working("b"), working("c"), working("d")];
        let folds = BTreeMap::from([("burning-tokens".to_owned(), 4)]);

        assert_eq!(
            tabs(&fold_entries(&list, &folds, Some("c"))),
            [("a", 2), ("c", 0)]
        );
        assert_eq!(tabs(&fold_entries(&list, &folds, None)), [("a", 3)]);
        assert_eq!(
            tabs(&fold_entries(&list, &BTreeMap::new(), None)),
            [("a", 0), ("b", 0), ("c", 0), ("d", 0)]
        );
    }

    #[test]
    fn a_group_that_grew_opens_again() {
        let list = [working("a"), working("b"), working("c")];
        let folds = BTreeMap::from([("burning-tokens".to_owned(), 2)]);
        let folded = fold_entries(&list, &folds, None);

        assert_eq!(folded.grown, ["burning-tokens"]);
        assert_eq!(folded.list.len(), 3);
        assert_eq!(folded.counts.get("burning-tokens"), Some(&3));
    }
}
