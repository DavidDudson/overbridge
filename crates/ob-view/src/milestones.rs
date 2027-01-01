//! The milestone log: what changed between two reads of a PR list, the stored log and its view.

use std::collections::{BTreeMap, BTreeSet};

use ob_proto::gui::{Milestone, MilestoneKind, Milestones};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The log keeps this many entries, the newest.
pub const KEPT: usize = 500;

/// The file under `<meta>` that holds the log.
pub const FILE: &str = "milestones.json";

/// Which list the two reads are of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The signed-in user's PRs.
    Own,
    /// PRs that ask the signed-in user for a review.
    Reviews,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Opened,
    Merged,
    Approved,
    ReviewRequested,
    Pushed,
}

impl Kind {
    /// A PR does this once, so a row that leaves a list and returns adds nothing.
    const fn once(self) -> bool {
        matches!(self, Self::Opened | Self::Merged)
    }
}

/// One stored entry. It holds what GitHub shows about a PR, never prompt or command text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub at_ms: u64,
    pub kind: Kind,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ws: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// A push's head before and after, so reading the last one again adds nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
}

/// The stored log, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Stored", into = "Stored")]
pub struct Log {
    pub entries: Vec<Entry>,
}

/// The file's shape. Pushes are apart because a server without that kind fails to read one among `entries`.
#[derive(Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    entries: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pushes: Vec<Entry>,
}

impl From<Stored> for Log {
    fn from(stored: Stored) -> Self {
        let mut entries = stored.entries;
        entries.extend(stored.pushes);
        entries.sort_by_key(|entry| entry.at_ms);

        Self { entries }
    }
}

impl From<Log> for Stored {
    fn from(log: Log) -> Self {
        let (pushes, entries) = log
            .entries
            .into_iter()
            .partition(|entry| entry.kind == Kind::Pushed);

        Self { entries, pushes }
    }
}

/// An event before it has a time and a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    /// The PR's head branch, which names its workspace.
    pub branch: Option<String>,
    pub by: Option<String>,
    pub from: Option<String>,
    pub head: Option<String>,
}

fn text<'row>(row: &'row Value, key: &str) -> Option<&'row str> {
    row.get(key)?.as_str()
}

fn key_of(row: &Value) -> Option<(&str, u64)> {
    Some((text(row, "repo")?, row.get("number")?.as_u64()?))
}

fn merged(row: &Value) -> bool {
    row.get("merged") == Some(&Value::Bool(true))
}

fn requested(row: &Value) -> bool {
    row.get("reviewRequested") != Some(&Value::Bool(false))
}

fn approvers(row: &Value) -> BTreeSet<&str> {
    row.get("approvedBy")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn found(kind: Kind, row: &Value, before: Option<&Value>, by: Option<&str>) -> Option<Found> {
    let (repo, number) = key_of(row)?;
    let branch = text(row, "branch").or_else(|| text(before?, "branch"));
    Some(Found {
        kind,
        repo: repo.to_owned(),
        number,
        title: text(row, "title").unwrap_or_default().to_owned(),
        url: text(row, "url")?.to_owned(),
        branch: branch.map(str::to_owned),
        by: by.map(str::to_owned),
        from: before
            .and_then(|before| text(before, "head"))
            .map(str::to_owned),
        head: text(row, "head").map(str::to_owned),
    })
}

/// A head that differs from the one read before; a row read without one says nothing.
fn pushed(row: &Value, before: Option<&Value>) -> Option<Found> {
    let was = text(before?, "head")?;
    let is = text(row, "head")?;

    (was != is)
        .then(|| found(Kind::Pushed, row, before, None))
        .flatten()
}

fn own(row: &Value, before: Option<&Value>) -> Vec<Found> {
    if merged(row) {
        let first = before.is_some_and(|before| !merged(before));
        return first
            .then(|| found(Kind::Merged, row, before, None))
            .flatten()
            .into_iter()
            .collect();
    }
    let opened = before
        .is_none()
        .then(|| found(Kind::Opened, row, None, None))
        .flatten();
    let approved = before
        .filter(|before| before.get("approvedBy").is_some())
        .into_iter()
        .flat_map(|held| {
            let had = approvers(held);
            approvers(row)
                .into_iter()
                .filter(move |login| !had.contains(login))
                .filter_map(|login| found(Kind::Approved, row, before, Some(login)))
        });

    opened
        .into_iter()
        .chain(pushed(row, before))
        .chain(approved)
        .collect()
}

fn review(row: &Value, before: Option<&Value>) -> Vec<Found> {
    let asks = requested(row) && !before.is_some_and(requested);

    let asked = asks
        .then(|| found(Kind::ReviewRequested, row, before, text(row, "author")))
        .flatten();

    pushed(row, before).into_iter().chain(asked).collect()
}

/// What happened between the rows of `old` and those of `new`.
#[must_use]
pub fn between(source: Source, old: &[Value], new: &[Value]) -> Vec<Found> {
    let before: BTreeMap<(&str, u64), &Value> = old
        .iter()
        .filter_map(|row| Some((key_of(row)?, row)))
        .collect();

    new.iter()
        .flat_map(|row| {
            let was = key_of(row).and_then(|key| before.get(&key).copied());
            match source {
                Source::Own => own(row, was),
                Source::Reviews => review(row, was),
            }
        })
        .collect()
}

/// A push's head before and after.
type Moved<'a> = (Option<&'a str>, Option<&'a str>);

impl Log {
    /// The log with `found` added at `now_ms`, each named by the workspace `ws_of` finds for its repo and branch.
    #[must_use]
    pub fn with(
        self,
        found: Vec<Found>,
        now_ms: u64,
        ws_of: impl Fn(&str, &str, u64) -> Option<String>,
    ) -> Self {
        let seen: BTreeSet<(Kind, &str, u64)> = self
            .entries
            .iter()
            .filter(|entry| entry.kind.once())
            .map(|entry| (entry.kind, entry.repo.as_str(), entry.number))
            .collect();
        let last: BTreeMap<(&str, u64), Moved<'_>> = self
            .entries
            .iter()
            .filter(|entry| entry.kind == Kind::Pushed)
            .map(|entry| {
                (
                    (entry.repo.as_str(), entry.number),
                    (entry.from.as_deref(), entry.head.as_deref()),
                )
            })
            .collect();
        let added: Vec<Entry> = found
            .into_iter()
            .filter(|new| !seen.contains(&(new.kind, new.repo.as_str(), new.number)))
            .filter(|new| {
                new.kind != Kind::Pushed
                    || last.get(&(new.repo.as_str(), new.number))
                        != Some(&(new.from.as_deref(), new.head.as_deref()))
            })
            .map(|new| Entry {
                at_ms: now_ms,
                ws: new
                    .branch
                    .as_deref()
                    .and_then(|branch| ws_of(&new.repo, branch, new.number)),
                kind: new.kind,
                repo: new.repo,
                number: new.number,
                title: new.title,
                url: new.url,
                by: new.by,
                from: new.from.filter(|_| new.kind == Kind::Pushed),
                head: new.head.filter(|_| new.kind == Kind::Pushed),
            })
            .collect();
        let mut entries = self.entries;
        entries.extend(added);
        let dropped = entries.len().saturating_sub(KEPT);
        entries.drain(..dropped);

        Self { entries }
    }
}

impl From<Kind> for MilestoneKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Opened => Self::Opened,
            Kind::Merged => Self::Merged,
            Kind::Approved => Self::Approved,
            Kind::ReviewRequested => Self::ReviewRequested,
            Kind::Pushed => Self::Pushed,
        }
    }
}

impl From<Entry> for Milestone {
    fn from(entry: Entry) -> Self {
        let Entry {
            at_ms,
            kind,
            repo,
            number,
            title,
            url,
            ws,
            by,
            ..
        } = entry;

        Self {
            at_ms,
            kind: kind.into(),
            repo,
            number,
            title,
            url,
            ws,
            by,
        }
    }
}

/// The view: newest first.
#[must_use]
pub fn milestones(log: Log) -> Milestones {
    Milestones {
        entries: log.entries.into_iter().rev().map(Milestone::from).collect(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn row(number: u64, extra: &Value) -> Value {
        let mut row =
            json!({"repo": "o/app", "number": number, "title": "t", "url": "u", "author": "ann"});
        if let (Some(row), Some(extra)) = (row.as_object_mut(), extra.as_object()) {
            row.extend(extra.clone());
        }
        row
    }

    fn kinds(source: Source, old: &[Value], new: &[Value]) -> Vec<(Kind, Option<String>)> {
        between(source, old, new)
            .into_iter()
            .map(|found| (found.kind, found.by))
            .collect()
    }

    #[rstest::rstest]
    #[case::opened(Source::Own, None, json!({}), vec![(Kind::Opened, None)])]
    #[case::unchanged(Source::Own, Some(json!({})), json!({}), vec![])]
    #[case::merged(Source::Own, Some(json!({})), json!({"merged": true}), vec![(Kind::Merged, None)])]
    #[case::still_merged(Source::Own, Some(json!({"merged": true})), json!({"merged": true}), vec![])]
    #[case::merged_unseen(Source::Own, None, json!({"merged": true}), vec![])]
    #[case::approvers_not_read_before(Source::Own, Some(json!({})), json!({"approvedBy": ["bo"]}), vec![])]
    #[case::approved(Source::Own, Some(json!({"approvedBy": ["bo"]})), json!({"approvedBy": ["bo", "cy"]}), vec![(Kind::Approved, Some("cy"))])]
    #[case::asked(Source::Reviews, None, json!({}), vec![(Kind::ReviewRequested, Some("ann"))])]
    #[case::asked_again(Source::Reviews, Some(json!({"reviewRequested": false})), json!({}), vec![(Kind::ReviewRequested, Some("ann"))])]
    #[case::still_asked(Source::Reviews, Some(json!({})), json!({}), vec![])]
    #[case::already_reviewed(Source::Reviews, None, json!({"reviewRequested": false}), vec![])]
    #[case::pushed(Source::Own, Some(json!({"head": "a"})), json!({"head": "b"}), vec![(Kind::Pushed, None)])]
    #[case::same_head(Source::Own, Some(json!({"head": "a"})), json!({"head": "a"}), vec![])]
    #[case::head_not_read_before(Source::Own, Some(json!({})), json!({"head": "b"}), vec![])]
    #[case::pushed_and_merged(Source::Own, Some(json!({"head": "a"})), json!({"head": "b", "merged": true}), vec![(Kind::Merged, None)])]
    #[case::pushed_to_review(Source::Reviews, Some(json!({"head": "a", "reviewRequested": false})), json!({"head": "b", "reviewRequested": false}), vec![(Kind::Pushed, None)])]
    fn what_changed_between_two_reads(
        #[case] source: Source,
        #[case] old: Option<Value>,
        #[case] new: Value,
        #[case] expected: Vec<(Kind, Option<&str>)>,
    ) {
        let old: Vec<Value> = old.iter().map(|extra| row(1, extra)).collect();

        let found = kinds(source, &old, &[row(1, &new)]);

        let expected: Vec<(Kind, Option<String>)> = expected
            .into_iter()
            .map(|(kind, by)| (kind, by.map(str::to_owned)))
            .collect();
        assert_eq!(found, expected);
    }

    #[test]
    fn a_merged_row_takes_its_branch_and_workspace_from_the_open_one() {
        let old = [row(1, &json!({"branch": "feat/a"}))];
        let new = [row(1, &json!({"merged": true}))];

        let log = Log::default().with(between(Source::Own, &old, &new), 7, |repo, branch, _| {
            (repo == "o/app" && branch == "feat/a").then(|| "w1".to_owned())
        });

        assert_eq!(
            log.entries
                .iter()
                .map(|entry| (entry.at_ms, entry.ws.as_deref()))
                .collect::<Vec<_>>(),
            [(7, Some("w1"))]
        );
    }

    #[test]
    fn a_pr_that_returns_to_the_list_is_not_opened_twice() {
        let open = [row(1, &json!({}))];
        let first = Log::default().with(between(Source::Own, &[], &open), 1, |_, _, _| None);

        let again = first
            .clone()
            .with(between(Source::Own, &[], &open), 2, |_, _, _| None);

        assert_eq!(again, first);
    }

    #[rstest::rstest]
    #[case::read_again_after_a_restart(&[("a", "c")], &[("a", "c")], &["c"])]
    #[case::a_later_push(&[("a", "b")], &[("b", "c")], &["b", "c"])]
    #[case::back_to_an_older_head(&[("a", "b"), ("b", "c")], &[("c", "b")], &["b", "c", "b"])]
    #[case::back_after_an_unread_move(&[("a", "b")], &[("c", "b")], &["b", "b"])]
    fn only_the_last_push_read_again_is_skipped(
        #[case] first: &[(&str, &str)],
        #[case] then: &[(&str, &str)],
        #[case] expected: &[&str],
    ) {
        let log = first
            .iter()
            .chain(then)
            .fold(Log::default(), |log, (was, is)| {
                let old = [row(1, &json!({"head": was}))];
                let new = [row(1, &json!({"head": is}))];
                log.with(between(Source::Own, &old, &new), 1, |_, _, _| None)
            });

        let heads: Vec<&str> = log
            .entries
            .iter()
            .filter_map(|entry| entry.head.as_deref())
            .collect();
        assert_eq!(heads, expected);
    }

    #[test]
    fn pushes_are_stored_apart_from_what_an_older_server_reads() {
        let old = [row(1, &json!({"head": "a"}))];
        let new = [row(1, &json!({"head": "b"}))];
        let log = Log::default()
            .with(between(Source::Own, &[], &old), 1, |_, _, _| None)
            .with(between(Source::Own, &old, &new), 2, |_, _, _| None);

        let stored = serde_json::to_value(&log).unwrap();

        assert_eq!(
            (&stored["entries"][0]["kind"], &stored["entries"][1]),
            (&json!("opened"), &Value::Null)
        );
        assert_eq!(stored["pushes"][0]["kind"], json!("pushed"));
        assert_eq!(serde_json::from_value::<Log>(stored).unwrap(), log);
    }

    #[test]
    fn the_log_keeps_the_newest_entries_and_the_view_leads_with_them() {
        let rows: Vec<Value> = (0..=500).map(|number| row(number, &json!({}))).collect();

        let view =
            milestones(Log::default().with(between(Source::Own, &[], &rows), 1, |_, _, _| None));

        assert_eq!(
            (
                view.entries.len(),
                view.entries.first().map(|entry| entry.number),
                view.entries.last().map(|entry| entry.number)
            ),
            (500, Some(500), Some(1))
        );
    }
}
