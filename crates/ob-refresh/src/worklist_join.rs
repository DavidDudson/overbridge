//! Joins the rows of one refresh: a GitHub issue or PR naming a Jira key is that ticket, and a description naming a
//! blocker is a guess. Readers leave `text` (the description) and `pulls` on a row for this, and both are removed here.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::worklist_board::key_of;
use ob_tickets::is_project_key;

/// Set on a row whose repo has `project-management.worklist-join: false`.
pub(crate) const UNJOINED: &str = "unjoined";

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

/// What may stand between a cue and a key, or between the keys of a list.
fn punct(ch: char) -> bool {
    ch.is_whitespace() || ":-*_[](<>\"'`,&".contains(ch)
}

/// Whether `word` only links the keys of a list, or is one of them.
fn lists(word: &str) -> bool {
    matches!(word, "and" | "or")
        || word.starts_with('#')
        || word.contains("://")
        || is_project_key(&word.to_ascii_uppercase())
}

/// A blank line ends a list.
fn blank_line(gap: &str) -> bool {
    gap.matches('\n').count() > 1
}

fn ends_in_cue(head: &str) -> bool {
    CUES.iter().any(|cue| {
        head.strip_suffix(cue)
            .is_some_and(|rest| !word_before(rest, rest.len()))
    })
}

/// Whether the words before `at` make what follows a blocker, alone or as one of a list.
fn after_cue(lower: &str, at: usize) -> bool {
    let mut head = lower.get(..at).unwrap_or("");

    loop {
        let (trimmed, gap) = head.split_at(head.trim_end_matches(punct).len());

        head = trimmed;

        if ends_in_cue(head) {
            return true;
        }
        let split = |ch: char| ch.is_whitespace() || "[](<>,&*`\"'".contains(ch);
        let start = head
            .char_indices()
            .rfind(|&(_, ch)| split(ch))
            .map_or(0, |(found, ch)| found.saturating_add(ch.len_utf8()));
        let (before, word) = head.split_at(start);

        if !lists(word) || blank_line(gap) {
            return false;
        }
        head = before;
    }
}

/// The tickets named right after a cue, each with the bytes of `rest` it ends at.
fn targets(rest: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut tail = rest.trim_start_matches(punct);

    if tail.len() == rest.len() {
        return found;
    }

    loop {
        let end = tail
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '#' | '-' | '_')))
            .unwrap_or(tail.len());
        let (token, after) = tail.split_at(end);
        let token = token.trim_end_matches(['-', '_']);

        if !(token.starts_with('#') || is_project_key(&token.to_ascii_uppercase())) {
            return found;
        }
        found.push((rest.len().saturating_sub(after.len()), token));
        let next = after.trim_start_matches(punct);

        if blank_line(after.split_at(after.len().saturating_sub(next.len())).0) {
            return found;
        }

        tail = next
            .strip_prefix("and ")
            .unwrap_or(next)
            .trim_start_matches(punct);
    }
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

/// The fields of a row a ticket takes over only where it has none.
fn facts_of(row: &Value) -> impl Iterator<Item = (&'static str, Value)> {
    ["owner", "pr", "priority", "subtaskProgress"]
        .into_iter()
        .filter_map(|name| Some((name, row.get(name)?.clone())))
}

fn fill(row: &mut Map<String, Value>, facts: impl IntoIterator<Item = (&'static str, Value)>) {
    for (name, value) in facts {
        row.entry(name).or_insert(value);
    }
}

/// What a ticket takes over from the rows and PRs that are it.
#[derive(Default)]
struct Joined {
    labels: Vec<Value>,
    links: Vec<Value>,
    repos: Vec<Value>,
    blocked_by: Vec<Value>,
    finished_blockers: Vec<Value>,
    /// The owner and PR read for the GitHub issue.
    facts: Vec<(&'static str, Value)>,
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

    let mut blocker = |token: &str| {
        let key = token
            .strip_prefix('#')
            .map_or_else(|| token.to_ascii_uppercase(), |number| key_of(repo, number));
        let key = aliases.get(&key).cloned().unwrap_or(key);
        let listed = keys.contains(&key) && !known.contains(&key.as_str());

        (key != own && listed && seen.insert(key.clone())).then_some(key)
    };

    for cue in CUES {
        for (at, _) in lower.match_indices(cue) {
            if word_before(&lower, at) {
                continue;
            }
            let start = at.saturating_add(cue.len());

            for (end, token) in targets(body.get(start..).unwrap_or("")) {
                let quote = body.get(at..start.saturating_add(end)).unwrap_or("");

                found.extend(blocker(token).map(|key| (at, json!({ "id": key, "quote": quote }))));
            }
        }
    }
    found.sort_by_key(|(at, _)| *at);

    found.into_iter().map(|(_, guess)| guess).collect()
}

/// Points `parent` and `epic` at the ticket an absorbed issue became.
fn realias(row: &mut Map<String, Value>, own: &str, aliases: &HashMap<String, String>) {
    for key in ["parent", "epic"] {
        let Some(ticket) = row
            .get(key)
            .and_then(Value::as_str)
            .and_then(|held| aliases.get(held))
        else {
            continue;
        };

        if ticket == own {
            row.shift_remove(key);
        } else {
            row.insert(key.to_owned(), json!(ticket));
        }
    }
}

fn realias_finished(row: &mut Map<String, Value>, own: &str, aliases: &HashMap<String, String>) {
    let Some(Value::Array(blockers)) = row.get_mut("finishedBlockers") else {
        return;
    };
    let mut seen = HashSet::new();

    blockers.retain_mut(|blocker| {
        let held = text(blocker, "id");
        let id = aliases.get(held).map_or(held, String::as_str).to_owned();
        let keep = id != own && seen.insert(id.clone());

        if let Value::Object(fields) = blocker {
            fields.insert("id".to_owned(), json!(id));
        }

        keep
    });
}

/// Gives a fresh ticket what it had from the reads that did not happen, as absorbed rows are never cached apart:
/// all of a `failed` repo, and the PR links of an `unread` one.
pub(crate) fn carry_joined(
    rows: &mut [Value],
    previous: &[Value],
    failed: &[String],
    unread: &[String],
) {
    let of = |repos: &[String], key: &str| {
        key.split_once('#')
            .is_some_and(|(repo, _)| repos.iter().any(|func| func == repo))
    };

    for row in rows {
        let Some(held) = previous
            .iter()
            .find(|held| is_project_key(text(held, "id")) && text(held, "id") == text(row, "id"))
        else {
            continue;
        };
        let links: Vec<Value> = list(held, "links")
            .iter()
            .filter(|link| {
                let id = text(link, "id");

                of(failed, id) || (text(link, "kind") == "pr" && of(unread, id))
            })
            .cloned()
            .collect();
        let Value::Object(fields) = row else {
            continue;
        };

        if links.iter().any(|link| of(failed, text(link, "id"))) {
            extend(fields, "blockedBy", list(held, "blockedBy").to_vec());
            extend(
                fields,
                "finishedBlockers",
                list(held, "finishedBlockers").to_vec(),
            );
            extend(fields, "labels", list(held, "labels").to_vec());
            extend(fields, "repos", list(held, "repos").to_vec());
            fill(fields, facts_of(held));
        }
        extend(fields, "links", links);
    }
}

/// The rows with each ticket once. `pulls` are the open PRs read beside the rows of a ticket system.
pub(crate) fn join_rows(rows: Vec<Value>, pulls: &[Value]) -> Vec<Value> {
    let tickets: Vec<String> = rows
        .iter()
        .map(|row| text(row, "id").to_owned())
        .filter(|id| is_project_key(id))
        .collect();
    let tickets: Vec<&str> = tickets.iter().map(String::as_str).collect();
    let mut joined: HashMap<String, Joined> = HashMap::new();
    let mut aliases: HashMap<String, String> = HashMap::new();
    let mut kept = Vec::new();

    for row in rows {
        let (repo, id) = (text(&row, "repo"), text(&row, "id"));
        let ticket = (!is_project_key(id) && row.get(UNJOINED).is_none())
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
        into.labels.extend(list(&row, "labels").iter().cloned());
        into.blocked_by
            .extend(list(&row, "blockedBy").iter().cloned());
        into.finished_blockers
            .extend(list(&row, "finishedBlockers").iter().cloned());
        into.facts.extend(facts_of(&row));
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
                realias(fields, &own, &aliases);
                extend(fields, "finishedBlockers", into.finished_blockers);
                realias_finished(fields, &own, &aliases);
                extend(fields, "labels", into.labels);
                extend(fields, "repos", into.repos);
                extend(fields, "links", own_pulls);
                extend(fields, "links", into.links);
                fill(fields, into.facts);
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
    fn a_joined_ticket_takes_an_owner_and_pr_it_has_none_of() {
        let rows = join_rows(
            vec![
                json!({ "repo": "app", "id": "ENG-1", "title": "t", "url": "j", "owner": "Dee", "blockedBy": [] }),
                issue(
                    "7",
                    &json!({ "title": "ENG-1", "owner": "sam", "pr": { "number": 9 } }),
                ),
            ],
            &[],
        );

        assert_eq!(
            (&rows[0]["owner"], &rows[0]["pr"]["number"]),
            (&json!("Dee"), &json!(9))
        );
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

    #[test]
    fn an_unjoined_issue_stays_its_own_row() {
        let rows = vec![
            issue("ENG-1", &json!({ "repo": "ENG" })),
            issue("4", &json!({ "title": "ENG-1: fix", "unjoined": true })),
        ];

        let ids: Vec<String> = join_rows(rows, &[])
            .iter()
            .map(|row| text(row, "id").to_owned())
            .collect();

        assert_eq!(ids, ["ENG-1", "4"]);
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

    #[test]
    fn a_blocker_in_a_list_keeps_its_row() {
        for body in [
            "Blocked by:\n- ENG-1",
            "Blocked by [ENG-1]",
            "**Blocked by:** ENG-1",
            "Blocked by https://x.test/browse/ENG-1",
            "Blocked by ENG-2 and ENG-1",
            "Blocked by `ENG-2`, ENG-1",
        ] {
            let tickets = ["ENG-1", "ENG-2"];

            assert_eq!(ticket_of(&[body], &tickets), None, "{body}");
        }
    }

    #[test]
    fn a_blank_line_ends_the_list_of_blockers() {
        assert_eq!(
            ticket_of(&["Depends on #12\n\nENG-1"], &["ENG-1"]),
            Some("ENG-1")
        );
    }

    #[test]
    fn an_unread_repo_keeps_its_pr_links() {
        let held = json!({"id":"ENG-1","links":[{"kind":"pr","id":"app#7","url":"u"}]});
        let mut rows = vec![json!({"id":"ENG-1"})];

        carry_joined(&mut rows, &[held], &[], &["app".to_owned()]);

        assert_eq!(rows[0]["links"][0]["id"], "app#7");
    }

    #[test]
    fn a_listed_blocker_is_a_guess_each() {
        let found: Vec<&str> = targets(": ENG-1, ENG-2 and #3 too")
            .into_iter()
            .map(|(_, token)| token)
            .collect();

        assert_eq!(found, ["ENG-1", "ENG-2", "#3"]);
    }

    #[test]
    fn a_finished_blocker_follows_the_ticket_its_issue_became() {
        let rows = vec![
            issue("ENG-1", &json!({ "repo": "ENG" })),
            issue("5", &json!({ "title": "ENG-1" })),
            issue(
                "6",
                &json!({ "finishedBlockers": [{ "id": "app#5", "title": "t", "url": "u" }] }),
            ),
        ];

        let out = join_rows(rows, &[]);

        assert_eq!(out[1]["finishedBlockers"][0]["id"], "ENG-1");
    }

    #[test]
    fn children_of_a_joined_issue_follow_it_and_its_labels_move() {
        let rows = vec![
            json!({"repo":"ENG","id":"ENG-1","labels":[]}),
            json!({"repo":"app","id":"5","title":"ENG-1 fix","labels":["urgent"]}),
            json!({"repo":"app","id":"6","title":"child","parent":"app#5","labels":[]}),
        ];

        let joined = join_rows(rows, &[]);

        assert_eq!(
            (&joined[0]["labels"], &joined[1]["parent"]),
            (&json!(["urgent"]), &json!("ENG-1"))
        );
    }

    #[test]
    fn a_ticket_takes_the_priority_its_issue_has() {
        let rows = vec![
            json!({"repo":"ENG","id":"ENG-1"}),
            json!({"repo":"app","id":"5","title":"ENG-1 fix","priority":0}),
        ];

        assert_eq!(join_rows(rows, &[])[0]["priority"], 0);
    }

    #[test]
    fn a_failed_repo_keeps_what_it_gave_the_ticket() {
        let held = json!({"id":"ENG-1","links":[{"kind":"issue","id":"app#5","url":"u"}],"blockedBy":["ENG-2"]});
        let mut rows = vec![json!({"id":"ENG-1","blockedBy":[]})];

        carry_joined(&mut rows, &[held], &["app".to_owned()], &[]);

        assert_eq!(
            (&rows[0]["links"][0]["id"], &rows[0]["blockedBy"]),
            (&json!("app#5"), &json!(["ENG-2"]))
        );
    }
}
