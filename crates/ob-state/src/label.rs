//! What a card calls its workspace, from the top cache: the tmux sidebar and the GUI name it alike.

use serde::Deserialize;

/// The fields of a top cache a card's label reads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Headline {
    #[serde(default)]
    pub headline: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub links: Vec<HeadLink>,
}

/// One link of a top cache; only a pull request's title is read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct HeadLink {
    #[serde(default)]
    pub pr: Option<HeadPr>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct HeadPr {
    #[serde(default)]
    pub title: Option<String>,
    /// False on a stacked PR the workspace does not claim; unset reads as claimed.
    #[serde(default)]
    pub claimed: Option<bool>,
}

/// A title without its conventional-commit prefix (`feat(scope): add x` is `add x`), or itself when nothing is left.
fn strip_conventional(title: &str) -> String {
    const TYPES: [&str; 11] = [
        "feat", "fix", "chore", "docs", "style", "refactor", "perf", "test", "build", "ci",
        "revert",
    ];
    let lower = title.to_ascii_lowercase();
    let stripped = TYPES
        .iter()
        .find(|word| lower.starts_with(**word))
        .and_then(|word| {
            let mut rest = title.get(word.len()..)?;

            if let Some(open) = rest.strip_prefix('(') {
                rest = open.split_once(')')?.1;
            }

            rest = rest.strip_prefix('!').unwrap_or(rest);

            rest.strip_prefix(':')
                .map(|after| after.trim_start().to_owned())
        });
    let trimmed = stripped.as_deref().unwrap_or(title).trim();

    if trimmed.is_empty() {
        title.to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// The headline without its first word, when it has a second one; a headline that starts with a space is kept whole.
fn headline_title(headline: &str) -> Option<String> {
    if !headline.contains(' ') {
        return None;
    }

    if headline.starts_with(char::is_whitespace) {
        return Some(headline.to_owned());
    }

    Some(
        headline
            .trim_start_matches(|letter: char| !letter.is_whitespace())
            .trim_start()
            .to_owned(),
    )
}

/// What every screen calls a workspace: the ticket's title, else a pull request's, with no id and no conventional
/// prefix, else the workspace name.
#[must_use]
pub fn sidebar_label(ws: &str, cache: &Headline) -> String {
    let ticket = cache
        .title
        .clone()
        .or_else(|| cache.headline.as_deref().and_then(headline_title));
    let pr = || {
        cache
            .links
            .iter()
            .filter_map(|link| link.pr.as_ref())
            .filter(|pr| pr.claimed != Some(false))
            .filter_map(|pr| pr.title.clone())
            .find(|title| !title.is_empty())
    };

    ticket
        .filter(|text| !text.is_empty())
        .or_else(pr)
        .map_or_else(|| ws.to_owned(), |text| strip_conventional(&text))
}

/// The work item id a card shows: `#12` for a numeric id, else the key as written; none with no headline.
#[must_use]
pub fn card_id(cache: &Headline) -> Option<String> {
    let id = cache
        .headline
        .as_deref()?
        .split_whitespace()
        .next()
        .filter(|_| {
            !cache
                .headline
                .as_deref()
                .is_some_and(|text| text.starts_with(char::is_whitespace))
        })?;

    Some(if id.chars().all(|digit| digit.is_ascii_digit()) {
        format!("#{id}")
    } else {
        id.to_owned()
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::*;

    #[rstest]
    #[case::ticket_over_pr(json!({"title": "Ticket", "links": [{"pr": {"title": "PR"}}]}), "Ticket")]
    #[case::pr_when_the_headline_is_only_an_id(json!({"headline": "ENG-1", "links": [{}, {"pr": {"title": "feat: PR"}}]}), "PR")]
    #[case::pr_when_the_title_is_empty(json!({"title": "", "links": [{"pr": {"title": "PR"}}]}), "PR")]
    #[case::claimed_pr_over_a_dependency(json!({"links": [{"pr": {"title": "Below", "claimed": false}}, {"pr": {"title": "Mine"}}]}), "Mine")]
    #[case::name_when_no_title(json!({"links": [{"pr": {}}]}), "w1")]
    fn a_label_is_the_ticket_then_the_pr_then_the_name(#[case] cache: Value, #[case] want: &str) {
        let head: Headline = serde_json::from_value(cache).expect("head");

        assert_eq!(sidebar_label("w1", &head), want);
    }
}
