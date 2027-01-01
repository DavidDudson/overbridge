use std::collections::{BTreeMap, BTreeSet, HashMap};

use ob_cli::Env;
use ob_proto::gui::{TopFlagged, TopMenuPr, TopMenuPrAct, TopMenuPrEntry, TopWatch};
use ob_proto::state::State;
use ob_proto::state_view::{self, StateError};
use ob_prs_cmd::{
    PrAction, PrRow, Stage, WatchMark, WatchStep, actions_of, stage_of, watch_key_step,
};
use ob_watch::{PrFacts, WatchConfig, watch_key, watch_marks};
use serde_json::Value;

use crate::ListFetch;

const UNLISTED: &str = "not in your PR list yet";
const MERGED: &str = "already merged";
const READY: &str = "ready: use Merge";
const UNWATCHED: &str = "not watched yet";
const WATCH_OFF: &str = "the watch is turned off";

fn entry(act: TopMenuPrAct, label: &str, refused: Option<String>) -> TopMenuPrEntry {
    TopMenuPrEntry {
        act,
        label: label.to_owned(),
        refused,
    }
}

fn entries(row: Option<&PrRow>, mark: Option<WatchMark>, opted_out: bool) -> Vec<TopMenuPrEntry> {
    let offered = row
        .filter(|row| row.merged != Some(true))
        .map_or_default(actions_of);
    let why_not = |action: PrAction| match row {
        None => Some(UNLISTED.to_owned()),
        Some(_) if offered.contains(&action) => None,
        Some(row) if row.merged == Some(true) => Some(MERGED.to_owned()),
        Some(row) => Some(stage_of(row).title().to_lowercase()),
    };
    let watch = |key: &str| match watch_key_step(key, row, mark) {
        Some(WatchStep::Run { .. }) => None,
        Some(WatchStep::Message(why)) => Some(why),
        None => Some(row.map_or(UNLISTED, |_| MERGED).to_owned()),
    };
    let ready = row.filter(|row| stage_of(row) == Stage::Ready);
    let auto = if offered.contains(&PrAction::NoAuto) {
        entry(TopMenuPrAct::NoAuto, "Stop auto-merge", None)
    } else {
        entry(
            TopMenuPrAct::Auto,
            "Turn on auto-merge",
            ready.map_or_else(|| why_not(PrAction::Auto), |_| Some(READY.to_owned())),
        )
    };
    let watching = match mark {
        None => "Watch the PR",
        Some(WatchMark::Paused) => "Resume watch",
        Some(WatchMark::Watching | WatchMark::Stuck) => "Pause watch",
    };

    vec![
        entry(
            TopMenuPrAct::Update,
            "Update branch",
            why_not(PrAction::Update),
        ),
        entry(
            TopMenuPrAct::Rerun,
            "Rerun failed checks",
            why_not(PrAction::Rerun),
        ),
        auto,
        entry(
            TopMenuPrAct::Watch,
            watching,
            watch("w").or_else(|| (mark.is_none() && !opted_out).then(|| UNWATCHED.to_owned())),
        ),
        entry(TopMenuPrAct::Wake, "Wake the workspace", watch("W")),
    ]
}

/// None where there is nothing to watch: the PR is unlisted or merged.
fn watch_of(row: Option<&PrRow>, mark: Option<WatchMark>, opted_out: bool) -> Option<TopWatch> {
    row.filter(|row| row.merged != Some(true))?;

    Some(match mark {
        Some(WatchMark::Watching) => TopWatch::Watching,
        Some(WatchMark::Paused) => TopWatch::Paused,
        Some(WatchMark::Stuck) => TopWatch::Stuck,
        None if opted_out => TopWatch::Off,
        None => TopWatch::Pending,
    })
}

fn offer(url: &str, row: Option<&PrRow>, mark: Option<WatchMark>, opted_out: bool) -> TopMenuPr {
    TopMenuPr {
        url: url.to_owned(),
        reference: row.map_or_default(|row| format!("{}#{}", row.repo, row.number)),
        head: row
            .and_then(|row| row.head.clone())
            .filter(|head| !head.is_empty()),
        watch: watch_of(row, mark, opted_out),
        flagged: None,
        entries: entries(row, mark, opted_out),
    }
}

/// What the watch gave up nudging about, while the pull request still reads as stuck.
fn flagged(state: Option<&State>, row: &PrRow, offered: &TopMenuPr) -> Option<TopFlagged> {
    offered.watch.filter(|watch| *watch == TopWatch::Stuck)?;
    let key = watch_key(&row.repo, row.number);

    state?
        .nudges
        .iter()
        .flat_map(BTreeMap::values)
        .filter(|nudge| nudge.flagged.is_some())
        .filter(|nudge| {
            nudge
                .prs
                .iter()
                .flatten()
                .any(|pr| pr.eq_ignore_ascii_case(&key))
        })
        .find_map(|nudge| {
            Some(TopFlagged {
                nudges: nudge.count,
                about: nudge.about.clone()?,
            })
        })
}

/// A watch turned off in the root config takes nothing on, whatever it marked before.
fn switched(offered: TopMenuPr, on: bool) -> TopMenuPr {
    if on {
        return offered;
    }

    TopMenuPr {
        watch: offered.watch.map(|_| TopWatch::Off),
        entries: offered
            .entries
            .into_iter()
            .map(|entry| TopMenuPrEntry {
                refused: match entry.act {
                    TopMenuPrAct::Watch => Some(WATCH_OFF.to_owned()),
                    TopMenuPrAct::Update
                    | TopMenuPrAct::Rerun
                    | TopMenuPrAct::Auto
                    | TopMenuPrAct::NoAuto
                    | TopMenuPrAct::Wake => entry.refused,
                },
                ..entry
            })
            .collect(),
        ..offered
    }
}

fn watch_on(env: &Env) -> bool {
    ob_cli::load_root_layers(&env.root.join("config.yml"), env.vocabulary).map_or(true, |layers| {
        let settings = layers.to_json();

        WatchConfig::from_json(settings.get("watch").unwrap_or(&Value::Null)).enabled
    })
}

fn cached_rows(list: ListFetch) -> Vec<PrRow> {
    list("prs")
        .and_then(|held| held.get("rows").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|row| serde_json::from_value(row).ok())
        .collect()
}

/// The state; none when there is no file.
fn read_state(env: &Env) -> Result<Option<State>, StateError> {
    state_view::read(std::fs::read_to_string(env.meta().join("state.json")))?
        .map(|state| serde_json::from_value(state).map_err(StateError::Syntax))
        .transpose()
}

/// With no readable state the watch is unknown: its entries are refused with the reason.
fn unread(offered: TopMenuPr, fault: &StateError) -> TopMenuPr {
    TopMenuPr {
        watch: None,
        entries: offered
            .entries
            .into_iter()
            .map(|entry| TopMenuPrEntry {
                refused: match entry.act {
                    TopMenuPrAct::Watch | TopMenuPrAct::Wake => Some(fault.to_string()),
                    TopMenuPrAct::Update
                    | TopMenuPrAct::Rerun
                    | TopMenuPrAct::Auto
                    | TopMenuPrAct::NoAuto => entry.refused,
                },
                ..entry
            })
            .collect(),
        ..offered
    }
}

const fn mark_of(mark: ob_watch::WatchMark) -> WatchMark {
    match mark {
        ob_watch::WatchMark::Watching => WatchMark::Watching,
        ob_watch::WatchMark::Paused => WatchMark::Paused,
        ob_watch::WatchMark::Stuck => WatchMark::Stuck,
    }
}

fn marks_of(state: &State, rows: &[PrRow]) -> HashMap<String, WatchMark> {
    let facts: Vec<PrFacts> = rows
        .iter()
        .map(|row| PrFacts {
            repo: row.repo.clone(),
            number: row.number,
            url: row.url.clone(),
            ..PrFacts::default()
        })
        .collect();

    watch_marks(state, &facts)
        .into_iter()
        .map(|(url, mark)| (url, mark_of(mark)))
        .collect()
}

#[must_use]
pub fn menu_prs(
    env: &Env,
    list: ListFetch,
    urls: &[String],
    busy: &BTreeSet<(String, u64)>,
) -> Vec<TopMenuPr> {
    let rows: Vec<PrRow> = cached_rows(list)
        .into_iter()
        .map(|row| {
            let held = busy.contains(&(row.repo.to_lowercase(), row.number));

            PrRow {
                busy: held.then_some(true),
                ..row
            }
        })
        .collect();
    let (state, fault) = match read_state(env) {
        Ok(state) => (state, None),
        Err(fault) => (None, Some(fault)),
    };
    let marks = state
        .as_ref()
        .map_or_default(|state| marks_of(state, &rows));
    let unwatched = state
        .as_ref()
        .and_then(|state| state.unwatched.clone())
        .unwrap_or_default();

    let on = watch_on(env);

    urls.iter()
        .map(|url| {
            let row = rows.iter().find(|row| row.url == *url);

            let opted_out = row.is_some_and(|row| {
                let key = format!("{}#{}", row.repo, row.number);
                unwatched.iter().any(|kept| kept.eq_ignore_ascii_case(&key))
            });

            let offered = switched(offer(url, row, marks.get(url).copied(), opted_out), on);
            let offered = match &fault {
                Some(fault) => unread(offered, fault),
                None => offered,
            };

            TopMenuPr {
                flagged: row.and_then(|row| flagged(state.as_ref(), row, &offered)),
                ..offered
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ob_proto::gui::TopMenuPrAct::{Auto, NoAuto, Rerun, Update, Wake, Watch};
    use ob_proto::gui::TopWatch;
    use ob_prs_cmd::{PrRow, WatchMark};
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::{Env, entries, menu_prs, offer, switched, watch_of};

    fn row(fields: &serde_json::Value) -> PrRow {
        let mut base = json!({
            "repo": "acme/app", "number": 12, "title": "t", "url": "u",
            "author": "me", "draft": false, "updatedAt": "2026-12-01T00:00:00Z",
        });
        for (key, value) in fields.as_object().into_iter().flatten() {
            base[key] = value.clone();
        }

        serde_json::from_value(base).unwrap()
    }

    #[rstest]
    #[case::behind(json!({"mergeState": "BEHIND"}), [(Update, true), (Rerun, false), (Auto, false)])]
    #[case::failing(json!({"ci": "failure"}), [(Update, false), (Rerun, true), (Auto, false)])]
    #[case::running(json!({"ci": "pending"}), [(Update, false), (Rerun, false), (Auto, true)])]
    #[case::armed(json!({"ci": "pending", "autoMerge": true}), [(Update, false), (Rerun, false), (NoAuto, true)])]
    #[case::merged(json!({"merged": true, "autoMerge": true}), [(Update, false), (Rerun, false), (Auto, false)])]
    #[case::ready(json!({"ci": "success", "reviewDecision": "APPROVED", "mergeState": "CLEAN"}), [(Update, false), (Rerun, false), (Auto, false)])]
    fn a_row_is_offered_what_its_stage_allows(
        #[case] fields: serde_json::Value,
        #[case] want: [(ob_proto::gui::TopMenuPrAct, bool); 3],
    ) {
        let got: Vec<_> = entries(Some(&row(&fields)), None, false)
            .into_iter()
            .take(3)
            .map(|entry| (entry.act, entry.refused.is_none()))
            .collect();

        assert_eq!(got, want);
    }

    #[rstest]
    #[case::watching(json!({}), Some(WatchMark::Watching), false, Some(TopWatch::Watching))]
    #[case::paused(json!({}), Some(WatchMark::Paused), false, Some(TopWatch::Paused))]
    #[case::opted_out(json!({}), None, true, Some(TopWatch::Off))]
    #[case::not_taken(json!({}), None, false, Some(TopWatch::Pending))]
    #[case::merged(json!({"merged": true}), Some(WatchMark::Watching), false, None)]
    fn the_watch_state_follows_the_mark_and_the_opt_out(
        #[case] fields: serde_json::Value,
        #[case] mark: Option<WatchMark>,
        #[case] opted_out: bool,
        #[case] want: Option<TopWatch>,
    ) {
        assert_eq!(watch_of(Some(&row(&fields)), mark, opted_out), want);
    }

    #[rstest]
    #[case::no_file(None, "not in your PR list yet")]
    #[case::not_json(
        Some("{"),
        "state.json: EOF while parsing an object at line 1 column 1"
    )]
    #[case::wrong_shape(Some("{}"), "state.json: missing field `version`")]
    fn a_damaged_state_refuses_the_watch_entries_with_the_reason(
        #[case] text: Option<&str>,
        #[case] want: &str,
    ) {
        let root = tempfile::tempdir().expect("tempdir");
        let env = Env {
            root: root.path().to_path_buf(),
            cwd: root.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        std::fs::create_dir_all(env.meta()).expect("meta");
        if let Some(text) = text {
            std::fs::write(env.meta().join("state.json"), text).expect("state");
        }

        let got = menu_prs(&env, |_| None, &["u".to_owned()], &BTreeSet::new());
        let refused: Vec<Option<String>> = got
            .into_iter()
            .flat_map(|pr| pr.entries)
            .filter(|entry| matches!(entry.act, Watch | Wake))
            .map(|entry| entry.refused)
            .collect();

        assert_eq!(refused, [Some(want.to_owned()), Some(want.to_owned())]);
    }

    #[test]
    fn a_watch_turned_off_reads_as_not_watched() {
        let watched = offer("u", Some(&row(&json!({}))), None, false);

        let off = switched(watched, false);
        let refused = off
            .entries
            .into_iter()
            .find(|entry| entry.act == Watch)
            .and_then(|entry| entry.refused);

        assert_eq!(off.watch, Some(TopWatch::Off));
        assert_eq!(refused.as_deref(), Some("the watch is turned off"));
    }

    #[test]
    fn watch_and_wake_follow_the_mark_and_an_unlisted_pr_is_refused_everything() {
        let read = |row: Option<&PrRow>, mark| -> Vec<(String, Option<String>)> {
            entries(row, mark, false)
                .into_iter()
                .filter(|entry| matches!(entry.act, Watch | Wake))
                .map(|entry| (entry.label, entry.refused))
                .collect()
        };
        let open = row(&json!({}));
        let none = |label: &str| (label.to_owned(), None);

        assert_eq!(
            read(Some(&open), Some(WatchMark::Paused)),
            [none("Resume watch"), none("Wake the workspace")]
        );
        assert_eq!(
            read(Some(&open), None),
            [
                (
                    "Watch the PR".to_owned(),
                    Some("not watched yet".to_owned())
                ),
                (
                    "Wake the workspace".to_owned(),
                    Some("acme/app#12 is not watched, so it has no workspace to wake".to_owned())
                )
            ]
        );
        assert_eq!(entries(Some(&open), None, true)[3].refused, None);
        assert!(
            entries(None, None, false)
                .iter()
                .all(|entry| entry.refused.as_deref() == Some("not in your PR list yet"))
        );
    }
}
