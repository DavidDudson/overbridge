//! Joins the rows of one refresh: a GitHub issue or PR naming a Jira key is that ticket, and a description naming a
//! blocker is a guess. Readers leave `text` (the description) and `pulls` on a row for this, and both are removed here.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::worklist::is_jira_key;
use crate::worklist_board::key_of;

/// The words that make the ticket after them a blocker.
const CUES: [&str; 6] = [
    "blocked by",
    "depends on",
    "waiting on",
    "after",
    "once",
    "needs",
];

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(row: &'a Value, key: &str) -> &'a [Value] {
    row.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn word_before(text: &str, at: usize) -> bool {
    text.get(..at)
        .and_then(|head| head.chars().next_back())
        .is_some_and(char::is_alphanumeric)
}

/// Whether the words just before `at` make what follows a blocker.
fn after_cue(lower: &str, at: usize) -> bool {
    let head = lower
        .get(..at)
        .unwrap_or("")
        .trim_end_matches(|ch: char| ch.is_whitespace() || ch == ':');

    CUES.iter().any(|cue| {
        head.strip_suffix(cue)
            .is_some_and(|rest| !word_before(rest, rest.len()))
    })
}

/// Where `text` first names `key` as itself rather than as a blocker.
fn names(text: &str, key: &str) -> Option<usize> {
    let lower = text.to_ascii_lowercase();
    let key = key.to_ascii_lowercase();

    lower.match_indices(&key).map(|(at, _)| at).find(|&at| {
        let end = at.saturating_add(key.len());
        let longer = lower
            .get(end..)
            .and_then(|tail| tail.chars().next())
            .is_some_and(char::is_alphanumeric);

        !word_before(&lower, at) && !longer && !after_cue(&lower, at)
    })
}

/// The ticket the first of `texts` to name one names.
fn ticket_of<'a>(texts: &[&str], tickets: &[&'a str]) -> Option<&'a str> {
    texts.iter().find_map(|text| {
        tickets
            .iter()
            .filter_map(|key| names(text, key).map(|at| (at, *key)))
            .min()
            .map(|(_, key)| key)
    })
}

fn pull_texts(pull: &Value) -> [&str; 3] {
    [
        text(pull, "branch"),
        text(pull, "title"),
        text(pull, "body"),
    ]
}

/// The ticket a GitHub issue row is: the branches and titles of its PRs say it before any description does.
fn ticket_of_row<'a>(row: &Value, tickets: &[&'a str]) -> Option<&'a str> {
    let pulls = list(row, "pulls");
    let mut texts: Vec<&str> = pulls.iter().map(|pull| text(pull, "branch")).collect();

    texts.extend(pulls.iter().map(|pull| text(pull, "title")));
    texts.push(text(row, "title"));
    texts.extend(pulls.iter().map(|pull| text(pull, "body")));
    texts.push(text(row, "text"));

    ticket_of(&texts, tickets)
}

fn pull_link(repo: &str, pull: &Value) -> Value {
    let number = pull.get("number").and_then(Value::as_u64).unwrap_or(0);

    json!({ "kind": "pr", "id": key_of(repo, &number.to_string()), "url": text(pull, "url") })
}

/// Appends to the array `key` of `row` what it does not hold yet.
fn extend(row: &mut Map<String, Value>, key: &str, more: Vec<Value>) {
    if more.is_empty() {
        return;
    }
    let slot = row.entry(key.to_owned()).or_insert_with(|| json!([]));

    if let Value::Array(held) = slot {
        for value in more {
            if !held.contains(&value) {
                held.push(value);
            }
        }
    }
}

/// What a ticket takes over from the rows and PRs that are it.
#[derive(Default)]
struct Joined {
    links: Vec<Value>,
    repos: Vec<Value>,
    blocked_by: Vec<Value>,
}

/// The blockers a description names, among the rows in `keys`.
fn guesses_of(
    row: &Value,
    own: &str,
    keys: &HashSet<String>,
    aliases: &HashMap<String, String>,
) -> Vec<Value> {
    let body = text(row, "text");
    let lower = body.to_ascii_lowercase();
    let repo = text(row, "repo");
    let known: Vec<&str> = list(row, "blockedBy")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut seen = HashSet::new();
    let mut found: Vec<(usize, Value)> = Vec::new();

    for cue in CUES {
        for (at, _) in lower.match_indices(cue) {
            if word_before(&lower, at) {
                continue;
            }
            let rest = body.get(at.saturating_add(cue.len())..).unwrap_or("");
            let target = rest.trim_start_matches(|ch: char| ch.is_whitespace() || ch == ':');

            if target.len() == rest.len() {
                continue;
            }
            let token: String = target
                .chars()
                .take_while(|&ch| ch.is_ascii_alphanumeric() || matches!(ch, '#' | '-' | '_'))
                .collect();
            let key = token
                .strip_prefix('#')
                .map_or_else(|| token.to_ascii_uppercase(), |number| key_of(repo, number));
            let key = aliases.get(&key).cloned().unwrap_or(key);

            if key == own
                || !keys.contains(&key)
                || known.contains(&key.as_str())
                || !seen.insert(key.clone())
            {
                continue;
            }
            let end = body
                .len()
                .saturating_sub(target.len())
                .saturating_add(token.len());
            let quote = body.get(at..end).unwrap_or("");

            found.push((at, json!({ "id": key, "quote": quote })));
        }
    }
    found.sort_by_key(|(at, _)| *at);

    found.into_iter().map(|(_, guess)| guess).collect()
}

/// The rows with each ticket once. `pulls` are the open PRs read beside the rows of a ticket system.
pub(crate) fn join_rows(rows: Vec<Value>, pulls: &[Value]) -> Vec<Value> {
    let tickets: Vec<String> = rows
        .iter()
        .map(|row| text(row, "id").to_owned())
        .filter(|id| is_jira_key(id))
        .collect();
    let tickets: Vec<&str> = tickets.iter().map(String::as_str).collect();
    let mut joined: HashMap<String, Joined> = HashMap::new();
    let mut aliases: HashMap<String, String> = HashMap::new();
    let mut kept = Vec::new();

    for row in rows {
        let (repo, id) = (text(&row, "repo"), text(&row, "id"));
        let ticket = (!is_jira_key(id))
            .then(|| ticket_of_row(&row, &tickets))
            .flatten();
        let Some(ticket) = ticket else {
            kept.push(row);

            continue;
        };
        let key = key_of(repo, id);
        let into = joined.entry(ticket.to_owned()).or_default();

        into.links
            .push(json!({ "kind": "issue", "id": key, "url": text(&row, "url") }));
        into.links.extend(list(&row, "links").iter().cloned());
        into.links
            .extend(list(&row, "pulls").iter().map(|pull| pull_link(repo, pull)));
        into.repos.push(json!(repo));
        into.blocked_by
            .extend(list(&row, "blockedBy").iter().cloned());
        aliases.insert(key, ticket.to_owned());
    }

    for pull in pulls {
        if let Some(ticket) = ticket_of(&pull_texts(pull), &tickets) {
            let link = pull_link(text(pull, "repo"), pull);

            joined
                .entry(ticket.to_owned())
                .or_default()
                .links
                .push(link);
        }
    }
    let keys: HashSet<String> = kept
        .iter()
        .map(|row| key_of(text(row, "repo"), text(row, "id")))
        .collect();

    kept.into_iter()
        .map(|mut row| {
            let own = key_of(text(&row, "repo"), text(&row, "id"));
            let repo = text(&row, "repo").to_owned();
            let own_pulls: Vec<Value> = list(&row, "pulls")
                .iter()
                .map(|pull| pull_link(&repo, pull))
                .collect();
            let into = joined.remove(&own).unwrap_or_default();

            if let Value::Object(fields) = &mut row {
                if let Some(Value::Array(blockers)) = fields.get_mut("blockedBy") {
                    blockers.extend(into.blocked_by);
                    let mut seen = HashSet::new();

                    *blockers = blockers
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|key| aliases.get(key).map_or(key, String::as_str))
                        .filter(|&key| key != own && seen.insert(key.to_owned()))
                        .map(|key| json!(key))
                        .collect();
                }
                extend(fields, "repos", into.repos);
                extend(fields, "links", own_pulls);
                extend(fields, "links", into.links);
            }

            if row.get("text").is_some() {
                let guesses = guesses_of(&row, &own, &keys, &aliases);

                if let Value::Object(fields) = &mut row {
                    fields.remove("guesses");
                    extend(fields, "guesses", guesses);
                }
            }

            if let Value::Object(fields) = &mut row {
                fields.shift_remove("text");
                fields.shift_remove("pulls");
            }

            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn issue(id: &str, extra: &Value) -> Value {
        let mut row = json!({ "repo": "app", "id": id, "title": "t", "url": format!("u/{id}"), "blockedBy": [] });

        for (key, value) in extra.as_object().unwrap() {
            row[key] = value.clone();
        }

        row
    }

    #[rstest]
    #[case::title(json!({ "title": "ENG-1: fix" }), true)]
    #[case::description(json!({ "text": "Part of ENG-1." }), true)]
    #[case::branch(json!({ "pulls": [{ "number": 7, "url": "p/7", "branch": "feat/eng-1-fix" }] }), true)]
    #[case::longer_key(json!({ "title": "ENG-12: fix" }), false)]
    #[case::blocker(json!({ "text": "Blocked by: ENG-1" }), false)]
    fn an_issue_naming_a_ticket_is_that_ticket(#[case] extra: Value, #[case] same: bool) {
        let rows = vec![
            issue("ENG-1", &json!({ "repo": "ENG" })),
            issue("5", &extra),
        ];

        assert_eq!(join_rows(rows, &[]).len(), if same { 1 } else { 2 });
    }

    #[test]
    fn a_joined_ticket_keeps_the_links_repos_and_blockers() {
        let rows = vec![
            issue("ENG-1", &json!({ "repo": "ENG", "repos": ["web"] })),
            issue("5", &json!({ "title": "ENG-1", "blockedBy": ["app#6"] })),
            issue("6", &json!({ "blockedBy": ["app#5"] })),
        ];
        let pulls = [json!({ "repo": "web", "number": 9, "url": "p/9", "title": "ENG-1" })];

        let out = join_rows(rows, &pulls);

        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["repos"], json!(["web", "app"]));
        assert_eq!(out[0]["blockedBy"], json!(["app#6"]));
        assert_eq!(
            out[0]["links"],
            json!([
                { "kind": "issue", "id": "app#5", "url": "u/5" },
                { "kind": "pr", "id": "web#9", "url": "p/9" },
            ])
        );
        assert_eq!(out[1]["blockedBy"], json!(["ENG-1"]));
    }

    #[rstest]
    #[case::number("Do this after #4.", json!([{ "id": "app#4", "quote": "after #4" }]))]
    #[case::ticket("Depends on: eng-1", json!([{ "id": "ENG-1", "quote": "Depends on: eng-1" }]))]
    #[case::not_listed("after #99", Value::Null)]
    #[case::inside_a_word("thereafter #4", Value::Null)]
    #[case::no_cue("See #4", Value::Null)]
    fn a_description_naming_a_blocker_is_a_guess(#[case] body: &str, #[case] want: Value) {
        let rows = vec![
            issue("ENG-1", &json!({ "repo": "ENG" })),
            issue("4", &json!({})),
            issue("5", &json!({ "text": body })),
        ];

        let out = join_rows(rows, &[]);

        assert_eq!(out[2]["guesses"], want);
        assert_eq!(out[2].get("text"), None);
        assert_eq!(out[2]["blockedBy"], json!([]));
    }
}
