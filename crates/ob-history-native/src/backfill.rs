//! The snapshots of workspaces `state.json` no longer claims: nothing else reads their PRs again, so a removed
//! workspace would keep the state it had at removal.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use ob_history::num::num;

use crate::lifecycle_query;
use crate::links::{self, Sources};

/// PRs one online export asks about: one query, so the export stays well inside its time limit and saves its progress.
const PER_EXPORT: usize = 25;

/// How long a PR asked about waits to be asked again, so one that cannot be read never starves the rest.
const RETRY_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;

type Key = (String, u64);

/// The snapshots of `names` that changed: recorded merges applied and, with `gh`, up to [`PER_EXPORT`] PRs read.
pub(crate) fn run<'a>(names: &[&'a str], src: &Sources<'_>, now: f64) -> Vec<(&'a str, Value)> {
    let noted = links::noted(src.meta);
    let held: Vec<(&str, Value, Value)> = names
        .iter()
        .filter_map(|&name| {
            let old = links::snapshot(src.meta, name)?;
            let applied = with_repos(old.clone(), |repo| {
                links::with_greens(repo, &noted, None, now)
            });

            Some((name, old, applied))
        })
        .collect();
    let asked = src
        .gh
        .map(|gh| (due(held.iter().map(|(.., links)| links), now), gh))
        .map(|(wanted, gh)| (lifecycle_query::read(gh, &wanted), wanted));

    held.into_iter()
        .filter_map(|(name, old, applied)| {
            let next = match &asked {
                Some((found, wanted)) => with_repos(applied, |repo| {
                    tried(
                        links::with_greens(repo, &noted, Some(found), now),
                        wanted,
                        now,
                    )
                }),
                None => applied,
            };

            (next != old).then_some((name, next))
        })
        .collect()
}

fn with_repos(mut links: Value, change: impl Fn(Map<String, Value>) -> Value) -> Value {
    if let Some(repos) = links.get_mut("repos").and_then(Value::as_array_mut) {
        *repos = std::mem::take(repos)
            .into_iter()
            .map(|mut repo| {
                let Some(fields) = repo.as_object_mut() else {
                    return repo;
                };

                change(std::mem::take(fields))
            })
            .collect();
    }
    links
}

fn key_of(slug: Option<&str>, pr: &Value) -> Option<Key> {
    Some((slug?.to_owned(), pr.get("number")?.as_u64()?))
}

/// The PRs to ask about: the never asked first, then the longest waiting.
fn due<'a>(snapshots: impl Iterator<Item = &'a Value>, now: f64) -> BTreeSet<Key> {
    let mut waiting: Vec<(f64, Key)> = snapshots
        .filter_map(|links| links.get("repos")?.as_array())
        .flatten()
        .flat_map(|repo| {
            let slug = repo.get("slug").and_then(Value::as_str);

            repo.get("prs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(move |pr| {
                    let at = pr.get("triedAt").and_then(Value::as_f64).unwrap_or(0.0);
                    let waited = now - at >= RETRY_MS;

                    (waited && pr.as_object().is_some_and(links::wants_lookup))
                        .then(|| Some((at, key_of(slug, pr)?)))?
                })
        })
        .collect();
    waiting.sort_by(|left, right| {
        left.0
            .total_cmp(&right.0)
            .then_with(|| left.1.cmp(&right.1))
    });

    let mut seen = BTreeSet::new();

    waiting
        .into_iter()
        .map(|(_, key)| key)
        .filter(|key| seen.len() < PER_EXPORT && seen.insert(key.clone()))
        .collect()
}

/// Stamps each PR of `repo` that was asked about.
fn tried(mut repo: Value, asked: &BTreeSet<Key>, now: f64) -> Value {
    let slug = repo.get("slug").and_then(Value::as_str).map(str::to_owned);

    for pr in repo
        .get_mut("prs")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if key_of(slug.as_deref(), pr).is_some_and(|key| asked.contains(&key))
            && let Some(pr) = pr.as_object_mut()
        {
            pr.insert("triedAt".to_owned(), num(now));
        }
    }
    repo
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::*;
    use crate::Gh;

    const DAY: f64 = RETRY_MS;

    fn removed_workspace(meta: &Path) {
        let links = json!({ "v": 1, "ws": "gone", "items": [], "repos": [
            { "repo": "app", "slug": "o/r", "prs": [{ "number": 7, "state": "merged" }] }
        ] });
        links::write_snapshot(meta, "gone", &links).expect("snapshot");
    }

    fn backfilled(meta: &Path, gh: Option<Gh<'_>>, now: f64) -> Vec<(String, Value)> {
        let src = Sources {
            meta,
            root: meta,
            slug: &|_| None,
            tops: &|_| None,
            gh,
        };

        run(&["gone"], &src, now)
            .into_iter()
            .map(|(name, links)| (name.to_owned(), links["repos"][0]["prs"][0].clone()))
            .collect()
    }

    #[test]
    fn a_removed_workspace_learns_when_its_pr_merged() {
        let dir = tempfile::tempdir().expect("tempdir");
        removed_workspace(dir.path());
        let reply = |_: &[&str]| {
            Some(
                json!({ "data": { "p0": { "pullRequest": {
                    "state": "MERGED", "mergedAt": "2026-01-02T00:00:00Z"
                } } } })
                .to_string(),
            )
        };

        let got = backfilled(dir.path(), Some(&reply), DAY);

        assert_eq!(got[0].1["mergedAt"], "2026-01-02T00:00:00Z");
    }

    #[test]
    fn a_recorded_merge_needs_no_gh() {
        let dir = tempfile::tempdir().expect("tempdir");
        removed_workspace(dir.path());
        std::fs::write(
            dir.path().join("pr-times.json"),
            r#"{"o/r#7":{"mergedAt":"2026-01-02T00:00:00Z"}}"#,
        )
        .expect("times");

        let got = backfilled(dir.path(), None, DAY);

        assert_eq!(got[0].1["mergedAt"], "2026-01-02T00:00:00Z");
    }

    #[test]
    fn a_pr_that_cannot_be_read_waits_a_day() {
        let dir = tempfile::tempdir().expect("tempdir");
        removed_workspace(dir.path());
        let calls = std::cell::Cell::new(0);
        let gh = |_: &[&str]| {
            calls.set(calls.get() + 1);
            None
        };

        for now in [DAY, DAY + 1.0, 2.0 * DAY] {
            for (_, links) in {
                let src = Sources {
                    meta: dir.path(),
                    root: dir.path(),
                    slug: &|_| None,
                    tops: &|_| None,
                    gh: Some(&gh),
                };
                run(&["gone"], &src, now)
            } {
                links::write_snapshot(dir.path(), "gone", &links).expect("snapshot");
            }
        }

        assert_eq!(calls.get(), 2);
    }
}
