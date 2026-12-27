//! `--by type`: a workspace's work type, derived when history is read from the facts its links keep, and the views of each type.

use std::collections::BTreeMap;

use serde_json::Value;

/// A workspace nothing names a type for.
pub(crate) const UNKNOWN: &str = "unknown";

/// The label lists of `perf.work-types`, by type.
pub type Labels = BTreeMap<String, Vec<String>>;

/// The linked item's title prefix, else a configured label of it, else a PR title's prefix, else [`UNKNOWN`].
#[must_use]
pub(crate) fn of(links: Option<&Value>, labels: &Labels) -> String {
    let Some(links) = links else {
        return UNKNOWN.to_owned();
    };
    // the branch's own item follows its parents
    let item = array(links, "items").last();

    item.and_then(|item| prefix(item.get("title")?.as_str()?))
        .or_else(|| item.and_then(|item| labelled(item, labels)))
        .or_else(|| {
            array(links, "repos")
                .flat_map(|repo| array(repo, "prs"))
                .find_map(|pr| prefix(pr.get("title")?.as_str()?))
        })
        .unwrap_or_else(|| UNKNOWN.to_owned())
}

fn array<'a>(of: &'a Value, key: &str) -> impl DoubleEndedIterator<Item = &'a Value> {
    of.get(key).and_then(Value::as_array).into_iter().flatten()
}

/// The word of a `word:`, `word!:` or `word(scope):` title, lowercased.
fn prefix(title: &str) -> Option<String> {
    let (head, _) = title.split_once(':')?;
    let head = head.strip_suffix('!').unwrap_or(head);
    let word = match head.split_once('(') {
        Some((word, scope)) => scope.ends_with(')').then_some(word)?,
        None => head,
    };

    (!word.is_empty() && word.chars().all(|ch| ch.is_alphabetic() || ch == '-'))
        .then(|| word.to_lowercase())
}

/// The first type, by name, listing one of the item's labels.
fn labelled(item: &Value, labels: &Labels) -> Option<String> {
    let held: Vec<String> = array(item, "labels")
        .filter_map(Value::as_str)
        .map(str::to_lowercase)
        .collect();

    labels
        .iter()
        .find(|(_, names)| names.iter().any(|name| held.contains(&name.to_lowercase())))
        .map(|(kind, _)| kind.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    #[rstest]
    #[case::scoped("feat(history): slice", Some("feat"))]
    #[case::breaking("Fix!: crash", Some("fix"))]
    #[case::hyphen("tech-debt: split", Some("tech-debt"))]
    #[case::sentence("Make this faster: now", None)]
    #[case::open_scope("feat(x: y", None)]
    #[case::no_colon("feat history", None)]
    fn a_title_prefix_is_one_word(#[case] title: &str, #[case] want: Option<&str>) {
        assert_eq!(prefix(title).as_deref(), want);
    }

    #[rstest]
    #[case::title_first(json!({"items": [{"title": "fix: a", "labels": ["kind/debt"]}]}), "fix")]
    #[case::then_label(json!({"items": [{"title": "Split it", "labels": ["Kind/Debt"]}], "repos": [{"prs": [{"title": "chore: b"}]}]}), "debt")]
    #[case::own_item_not_parent(json!({"items": [{"title": "feat: epic"}, {"title": "A child"}]}), "unknown")]
    #[case::then_pr(json!({"items": [{"title": "A"}], "repos": [{"prs": [{}, {"title": "chore: b"}]}]}), "chore")]
    #[case::nothing(json!({}), "unknown")]
    fn the_type_comes_from_the_item_then_the_pr(#[case] links: Value, #[case] want: &str) {
        let labels = Labels::from([("debt".to_owned(), vec!["kind/debt".to_owned()])]);

        assert_eq!(of(Some(&links), &labels), want);
    }

    #[test]
    fn no_label_means_a_type_unless_configured() {
        let links = json!({"items": [{"title": "A", "labels": ["bug", "enhancement"]}]});

        assert_eq!(of(Some(&links), &Labels::new()), "unknown");
    }
}
