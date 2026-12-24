//! The turn scope of `GET /view/diff/<ws>`: which trees a turn compares, from the turn record the hook keeps.

use std::path::Path;

use ob_action::{DiffHost, DiffView, Failure, Git, RepoTrees, TurnSpan};
use ob_turn::ring::{self, Trees, Turn};
use ob_turn::snapshot::{self, Options};

/// The record of one workspace's turns, as the hook left it.
#[derive(Debug, Default)]
struct Record {
    /// Oldest first.
    ring: Vec<Turn>,
    /// The newest turn's start.
    start: Option<(f64, Trees)>,
}

fn millis(at: f64) -> Option<u64> {
    format!("{at}").parse().ok()
}

fn clock(at: u64) -> String {
    i64::try_from(at)
        .ok()
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map_or_else(
            || "--:--".to_owned(),
            |time| {
                jiff::tz::TimeZone::system()
                    .to_datetime(time)
                    .strftime("%H:%M")
                    .to_string()
            },
        )
}

/// The turn `at` names, or the newest when it names none, with its neighbours; `None` when no turn is recorded.
fn span_of(record: &Record, at: Option<u64>) -> Option<TurnSpan> {
    let turns: Vec<u64> = record
        .ring
        .iter()
        .filter_map(|turn| millis(turn.at))
        .collect();
    let newest = record
        .start
        .as_ref()
        .and_then(|(at, _)| millis(*at))
        .or_else(|| turns.last().copied())?;
    let shown = at.unwrap_or(newest);
    Some(TurnSpan {
        at: shown,
        latest: shown == newest,
        clock: clock(shown),
        older: turns.iter().rev().find(|turn| **turn < shown).copied(),
        newer: turns.iter().find(|turn| **turn > shown).copied(),
    })
}

/// Each repo's trees for the turn of `span`: from its start to its end, or to `now` for the newest turn and one still running.
fn trees_of(
    record: &Record,
    span: &TurnSpan,
    now: impl Fn(&str) -> Option<String>,
) -> Vec<RepoTrees> {
    let pinned = record
        .ring
        .iter()
        .find(|turn| millis(turn.at) == Some(span.at));
    let (start, end) = if span.latest {
        (record.start.as_ref().map(|(_, start)| start), None)
    } else {
        (
            pinned.map(|turn| &turn.start),
            pinned.and_then(|turn| turn.end.as_ref()),
        )
    };
    start
        .into_iter()
        .flatten()
        .filter_map(|(repo, base)| {
            let against = end.map_or_else(
                || now(repo),
                |end| {
                    end.iter()
                        .find(|(name, _)| name == repo)
                        .map(|(_, tree)| tree.clone())
                },
            )?;
            Some(RepoTrees {
                repo: repo.clone(),
                base: base.clone(),
                against,
            })
        })
        .collect()
}

/// The diff of the turn `at` names in `ws`, the newest when it names none. A turn with nothing to show carries the reason.
pub(crate) fn view<G: Git>(
    host: &DiffHost<G>,
    meta: &Path,
    ws: &str,
    at: Option<u64>,
) -> Result<DiffView, Failure> {
    // the name reaches the record's path before the host checks it
    if ws.starts_with('.') || ws.contains(['/', '\\', '\0']) {
        return Err(Failure::new(format!("{ws:?} is not a workspace name")));
    }
    let record = Record {
        ring: ring::read(meta, ws),
        start: snapshot::read_start(meta, ws),
    };
    let noted = |turn: Option<TurnSpan>, note: &str| DiffView {
        turn,
        note: Some(note.to_owned()),
        ..DiffView::default()
    };
    let Some(span) = span_of(&record, at) else {
        return Ok(noted(None, "no turn recorded yet: send a prompt first"));
    };
    let trees = trees_of(&record, &span, |repo| {
        snapshot::worktree_tree(&host.root().join(ws).join(repo), &Options::default())
    });
    if trees.is_empty() {
        return Ok(noted(Some(span), "this turn is no longer kept"));
    }
    let repos = match host.between(ws, &trees) {
        Ok(repos) => repos,
        Err(error) => {
            let note = format!("cannot compare this turn's trees (pruned from git?): {error}");
            return Ok(noted(Some(span), &note));
        }
    };
    let unread = repos
        .iter()
        .map(|repo| repo.error.as_deref())
        .collect::<Option<Vec<_>>>()
        .and_then(|errors| errors.first().copied());
    let note = unread.map_or_else(
        || {
            repos
                .iter()
                .all(|repo| repo.diff.is_empty() && repo.error.is_none())
                .then(|| "no changes in this turn".to_owned())
        },
        |error| {
            Some(format!(
                "cannot compare this turn's trees (pruned from git?): {error}"
            ))
        },
    );
    Ok(DiffView {
        repos,
        turn: Some(span),
        note,
        ..DiffView::default()
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ob_action::SystemGit;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const LIMIT: Duration = Duration::from_secs(10);

    fn turn(at: f64, end: Option<&str>) -> Turn {
        Turn {
            at,
            start: vec![("r".to_owned(), format!("s{at}"))],
            end: end.map(|tree| vec![("r".to_owned(), tree.to_owned())]),
            prompt: None,
            ended_at: None,
            files: None,
        }
    }

    fn record() -> Record {
        Record {
            ring: vec![
                turn(1.0, Some("e1")),
                turn(2.0, Some("e2")),
                turn(3.0, None),
            ],
            start: Some((3.0, vec![("r".to_owned(), "s3".to_owned())])),
        }
    }

    #[rstest]
    #[case(None, (3, true, Some(2), None), ("s3", "now"))]
    #[case(Some(3), (3, true, Some(2), None), ("s3", "now"))]
    #[case(Some(2), (2, false, Some(1), Some(3)), ("s2", "e2"))]
    #[case(Some(1), (1, false, None, Some(2)), ("s1", "e1"))]
    fn a_turn_names_its_neighbours_and_compares_its_own_trees(
        #[case] at: Option<u64>,
        #[case] want: (u64, bool, Option<u64>, Option<u64>),
        #[case] trees: (&str, &str),
    ) {
        let record = record();
        let span = span_of(&record, at).expect("a turn");
        let picked = trees_of(&record, &span, |_| Some("now".to_owned()));

        assert_eq!(
            (
                (span.at, span.latest, span.older, span.newer),
                picked
                    .iter()
                    .map(|pair| (pair.base.as_str(), pair.against.as_str()))
                    .collect::<Vec<_>>()
            ),
            (want, vec![trees])
        );
    }

    #[rstest]
    #[case(None, "no turn recorded yet: send a prompt first")]
    #[case(Some(7), "no turn recorded yet: send a prompt first")]
    fn a_workspace_with_no_record_says_why_it_is_empty(
        #[case] at: Option<u64>,
        #[case] note: &str,
    ) {
        let root = tempfile::tempdir().expect("tempdir");
        let host = DiffHost::new(root.path().to_path_buf(), SystemGit::new(LIMIT), 0);

        let view = view(&host, &root.path().join("meta"), "w", at).expect("view");

        assert_eq!((view.note.as_deref(), view.turn), (Some(note), None));
    }

    #[test]
    fn the_last_turn_shows_what_changed_since_it_began_and_a_pruned_one_says_so() {
        let root = tempfile::tempdir().expect("tempdir");
        let repo = root.path().join("w").join("r");
        std::fs::create_dir_all(&repo).expect("repo dir");
        SystemGit::new(LIMIT)
            .run(&repo, &["init", "-q"], "")
            .expect("init");
        std::fs::write(repo.join("a.txt"), "one\n").expect("write");
        let start = snapshot::worktree_tree(&repo, &Options::default()).expect("tree");
        std::fs::write(repo.join("a.txt"), "two\n").expect("edit");
        let meta = root.path().join("meta");
        let path = snapshot::turn_snapshot_path(&meta, "w");
        std::fs::create_dir_all(path.parent().expect("parent")).expect("meta");
        let host = DiffHost::new(root.path().to_path_buf(), SystemGit::new(LIMIT), 0);
        let read = |tree: &str| {
            std::fs::write(&path, format!(r#"{{"at":5,"trees":{{"r":"{tree}"}}}}"#))
                .expect("record");
            let view = view(&host, &meta, "w", None).expect("view");
            (
                view.repos.iter().any(|repo| repo.diff.contains("+two")),
                view.note
                    .map(|note| note.starts_with("cannot compare this turn's trees")),
            )
        };

        assert_eq!(
            [read(&start), read(&"0".repeat(40))],
            [(true, None), (false, Some(true))]
        );
        let other = root.path().join("w").join("s");
        std::fs::create_dir_all(&other).expect("repo dir");
        SystemGit::new(LIMIT)
            .run(&other, &["init", "-q"], "")
            .expect("init");
        std::fs::write(
            &path,
            format!(
                r#"{{"at":5,"trees":{{"r":"{start}","s":"{}"}}}}"#,
                "0".repeat(40)
            ),
        )
        .expect("record");
        let both = view(&host, &meta, "w", None).expect("view");

        assert_eq!(
            (
                both.repos
                    .iter()
                    .map(|repo| (repo.repo.as_str(), repo.error.is_some()))
                    .collect::<Vec<_>>(),
                both.note
            ),
            (vec![("r", false), ("s", true)], None)
        );
    }
}
