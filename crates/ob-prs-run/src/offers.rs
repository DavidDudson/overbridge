use ob_cli::Env;
use ob_proto::gui::{TopMenuPr, TopMenuPrAct, TopMenuPrEntry};
use ob_prs_cmd::{PrAction, PrRow, WatchMark, WatchStep, actions_of, stage_of, watch_key_step};

use crate::{Table, cached_rows, facts};

const UNLISTED: &str = "not in your PR list yet";
const MERGED: &str = "already merged";

fn entry(act: TopMenuPrAct, label: &str, refused: Option<String>) -> TopMenuPrEntry {
    TopMenuPrEntry {
        act,
        label: label.to_owned(),
        refused,
    }
}

fn entries(row: Option<&PrRow>, mark: Option<WatchMark>) -> Vec<TopMenuPrEntry> {
    let offered = row.map_or_default(actions_of);
    let why_not = |action: PrAction| match row {
        None => Some(UNLISTED.to_owned()),
        Some(_) if offered.contains(&action) => None,
        Some(row) if row.merged == Some(true) => Some(MERGED.to_owned()),
        Some(row) => Some(format!(
            "not now: {}",
            stage_of(row).look().title.to_lowercase()
        )),
    };
    let watch = |key: &str| match watch_key_step(key, row, mark) {
        Some(WatchStep::Run { .. }) => None,
        Some(WatchStep::Message(why)) => Some(why),
        None => Some(row.map_or(UNLISTED, |_| MERGED).to_owned()),
    };
    let auto = if offered.contains(&PrAction::NoAuto) {
        entry(TopMenuPrAct::NoAuto, "Stop auto-merge", None)
    } else {
        entry(
            TopMenuPrAct::Auto,
            "Turn on auto-merge",
            why_not(PrAction::Auto),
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
        entry(TopMenuPrAct::Watch, watching, watch("w")),
        entry(TopMenuPrAct::Wake, "Wake the workspace", watch("W")),
    ]
}

fn offer(url: &str, row: Option<&PrRow>, mark: Option<WatchMark>) -> TopMenuPr {
    TopMenuPr {
        url: url.to_owned(),
        reference: row.map_or_default(|row| format!("{}#{}", row.repo, row.number)),
        head: row
            .and_then(|row| row.head.clone())
            .filter(|head| !head.is_empty()),
        entries: entries(row, mark),
    }
}

#[must_use]
pub fn menu_prs(env: &Env, urls: &[String]) -> Vec<TopMenuPr> {
    let rows = cached_rows(env, Table::Prs);
    let marks = facts::read_state(env).map_or_default(|state| facts::watch_of(&state, &rows).marks);

    urls.iter()
        .map(|url| {
            let row = rows.iter().find(|row| row.url == *url);

            offer(url, row, marks.get(url).copied())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::TopMenuPrAct::{Auto, NoAuto, Rerun, Update, Wake, Watch};
    use ob_prs_cmd::{PrRow, WatchMark};
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::entries;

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
    #[case::merged(json!({"merged": true}), [(Update, false), (Rerun, false), (Auto, false)])]
    fn a_row_is_offered_what_its_stage_allows(
        #[case] fields: serde_json::Value,
        #[case] want: [(ob_proto::gui::TopMenuPrAct, bool); 3],
    ) {
        let got: Vec<_> = entries(Some(&row(&fields)), None)
            .into_iter()
            .take(3)
            .map(|entry| (entry.act, entry.refused.is_none()))
            .collect();

        assert_eq!(got, want);
    }

    #[test]
    fn watch_and_wake_follow_the_mark_and_an_unlisted_pr_is_refused_everything() {
        let read = |row: Option<&PrRow>, mark| -> Vec<(String, Option<String>)> {
            entries(row, mark)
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
                none("Watch the PR"),
                (
                    "Wake the workspace".to_owned(),
                    Some("acme/app#12 is not watched, so it has no workspace to wake".to_owned())
                )
            ]
        );
        assert!(
            entries(None, None)
                .iter()
                .all(|entry| entry.refused.as_deref() == Some("not in your PR list yet"))
        );
    }
}
