//! Repos a wait or an `--on-pr` block reads that GitHub says it does not have: since when, and whom to tell.

use std::collections::{BTreeMap, BTreeSet};

use ob_proto::state::{State, Workspace};
use serde::{Deserialize, Serialize};

use crate::blocker::{describe_blocker, pr_blocked};
use crate::waits::{describe_wait, waiting};

/// How long a repo stays not found before its waiters are told.
pub const UNREADABLE_AFTER_MS: u64 = 24 * 60 * 60 * 1_000;

/// One repo's run of not-found reads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unreadable {
    /// The first not-found read, epoch ms.
    pub since: u64,
    /// What was told, by [`UnreadableNotice::keys`].
    #[serde(default)]
    pub told: BTreeSet<String>,
}

/// By lowercased slug.
pub type UnreadableRepos = BTreeMap<String, Unreadable>;

/// By lowercased slug, then workspace, then one wait or block (when it was registered, and what it is): how it is
/// said.
pub type RepoReaders = BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>>;

/// What one pass read; a repo in neither set failed another way.
#[derive(Debug, Clone, Default)]
pub struct RepoReads {
    pub read: BTreeSet<String>,
    pub missing: BTreeSet<String>,
}

/// One workspace to tell about one repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadableNotice {
    pub ws: String,
    pub slug: String,
    pub what: String,
    pub since: u64,
    /// One per wait or block it names: a new one is told too.
    pub keys: BTreeSet<String>,
}

impl UnreadableNotice {
    /// Inbox id.
    #[must_use]
    pub fn id(&self) -> String {
        let keys: Vec<&str> = self.keys.iter().map(String::as_str).collect();

        format!("unreadable:{}:{}:{}", self.slug, self.since, keys.join(","))
    }

    #[must_use]
    pub fn prompt(&self) -> String {
        format!(
            "GitHub has not found {} for a day: it was deleted, or your access to it is gone. This holds up {}. Nothing was cleared, so it still wakes you if the repo can be read again. If it will not be, register something else to wait on or continue without it.",
            self.slug, self.what
        )
    }
}

/// Every repo a wait or an `--on-pr` block reads, and who reads it.
pub fn repo_readers(state: &State, removing: impl Fn(&Workspace) -> bool + Copy) -> RepoReaders {
    let waits = waiting(state, removing)
        .flat_map(|(ws, waits)| waits.iter().map(move |wait| (ws, wait)))
        .filter_map(|(ws, wait)| {
            Some((
                wait.slug.as_deref()?,
                ws,
                wait.since.as_str(),
                format!("your wait for {}", describe_wait(wait)),
            ))
        });
    let blocks = pr_blocked(state, removing)
        .into_iter()
        .map(|(ws, _blocked, on)| {
            let since = state
                .workspaces
                .get(ws)
                .and_then(|record| record.iceboxed.as_ref())
                .map_or("", |ice| ice.since.as_str());

            (
                on.slug.as_str(),
                ws,
                since,
                format!("your block on {}", describe_blocker(on)),
            )
        });

    waits.chain(blocks).fold(
        RepoReaders::new(),
        |mut readers, (slug, ws, since, what)| {
            readers
                .entry(slug.to_lowercase())
                .or_default()
                .entry(ws.to_owned())
                .or_default()
                .insert(format!("{since} {what}"), what);
            readers
        },
    )
}

/// The runs after this pass, and the notices now due. Only a read of the repo, or nothing waiting on it, ends a run;
/// only a pass that found it missing sends.
#[must_use]
pub fn unreadable_step(
    held: &UnreadableRepos,
    readers: &RepoReaders,
    reads: &RepoReads,
    now_ms: u64,
) -> (UnreadableRepos, Vec<UnreadableNotice>) {
    let next: UnreadableRepos = readers
        .keys()
        .filter(|slug| !reads.read.contains(*slug))
        .filter_map(|slug| {
            let fresh = reads.missing.contains(slug).then(|| Unreadable {
                since: now_ms,
                told: BTreeSet::new(),
            });

            Some((slug.clone(), held.get(slug).cloned().or(fresh)?))
        })
        .collect();
    let due = next
        .iter()
        .filter(|(slug, run)| {
            reads.missing.contains(*slug) && now_ms.saturating_sub(run.since) >= UNREADABLE_AFTER_MS
        })
        .flat_map(|(slug, run)| {
            readers
                .get(slug)
                .into_iter()
                .flatten()
                .map(move |(ws, reading)| UnreadableNotice {
                    ws: ws.clone(),
                    slug: slug.clone(),
                    what: reading.values().cloned().collect::<Vec<_>>().join(" and "),
                    since: run.since,
                    keys: reading.keys().map(|key| format!("{ws}: {key}")).collect(),
                })
                .filter(move |notice| !notice.keys.is_subset(&run.told))
        })
        .collect();

    (next, due)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    const DAY: u64 = 86_400_000;

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    fn readers() -> RepoReaders {
        let reading = BTreeMap::from([("t your wait".to_owned(), "your wait".to_owned())]);
        let what = BTreeMap::from([("ws".to_owned(), reading)]);

        BTreeMap::from([("o/r".to_owned(), what)])
    }

    fn held(told: &[&str]) -> UnreadableRepos {
        let run = Unreadable {
            since: 1,
            told: set(told),
        };

        BTreeMap::from([("o/r".to_owned(), run)])
    }

    #[rstest]
    #[case::first_miss(None, "missing", 5, (Some(5), 0))]
    #[case::short_of_a_day(Some(&[][..]), "missing", DAY, (Some(1), 0))]
    #[case::a_day(Some(&[][..]), "missing", DAY + 1, (Some(1), 1))]
    #[case::registered_again(Some(&["ws: s your wait"][..]), "missing", DAY + 1, (Some(1), 1))]
    #[case::told_before(Some(&["ws: t your wait", "ws: t lifted"][..]), "missing", DAY + 1, (Some(1), 0))]
    #[case::other_failure(Some(&[][..]), "failed", DAY + 1, (Some(1), 0))]
    #[case::other_failure_first(None, "failed", 5, (None, 0))]
    #[case::readable_again(Some(&[][..]), "read", DAY + 1, (None, 0))]
    fn a_repo_is_told_of_after_a_day_of_not_found(
        #[case] told: Option<&[&str]>,
        #[case] outcome: &str,
        #[case] now: u64,
        #[case] expected: (Option<u64>, usize),
    ) {
        let slugs = |on: &str| set(if outcome == on { &["o/r"] } else { &[] });
        let reads = RepoReads {
            read: slugs("read"),
            missing: slugs("missing"),
        };
        let before = told.map_or_else(UnreadableRepos::new, held);

        let (next, due) = unreadable_step(&before, &readers(), &reads, now);

        assert_eq!((next.get("o/r").map(|run| run.since), due.len()), expected);
    }

    #[test]
    fn a_repo_nothing_waits_on_is_forgotten() {
        let (next, _due) =
            unreadable_step(&held(&[]), &RepoReaders::new(), &RepoReads::default(), DAY);

        assert_eq!(next, UnreadableRepos::new());
    }

    #[test]
    fn waits_and_blocks_read_their_repo() {
        let state: State = serde_json::from_value(json!({"version": 1, "workspaces": {
            "a": {"repos": {}, "waits": [{"kind": "pr-merged", "since": "", "slug": "O/R", "number": 3},
                {"kind": "after", "since": "", "at": 1}]},
            "b": {"repos": {}, "iceboxed": {"since": "", "blocked": {"onPr": {"slug": "o/r", "pr": 4}}}},
        }}))
        .expect("a state");

        let got = repo_readers(&state, |_| false);

        let said: Vec<_> = got
            .iter()
            .flat_map(|(slug, by_ws)| {
                by_ws
                    .iter()
                    .map(move |(ws, reading)| (slug, ws, reading.values().collect::<Vec<_>>()))
            })
            .collect();
        let repo = "o/r".to_owned();
        assert_eq!(
            said,
            [
                (
                    &repo,
                    &"a".to_owned(),
                    vec![&"your wait for O/R#3 to merge".to_owned()]
                ),
                (
                    &repo,
                    &"b".to_owned(),
                    vec![&"your block on o/r#4".to_owned()]
                ),
            ]
        );
    }
}
