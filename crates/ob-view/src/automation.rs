//! The Audit screen's view of the automation log: the filters its path names, and the rows of a page.

use std::collections::BTreeSet;

use ob_automation::{Cursor, Entry, Outcome, Query};
use ob_proto::gui::{Automation, AutomationOutcome, AutomationRow};
use ob_units::Millis;
use serde::Deserialize;

/// Rows of one page.
pub const PAGE_ROWS: usize = 100;

const HOUR_MS: u64 = 3_600_000;

/// The read `/view/automation/<window>~<outcome>~<ws>~<action>~<cursor>` asks for; an empty or missing part does not
/// narrow. None for a part that names nothing.
#[must_use]
pub fn query(arg: &str, now_ms: u64) -> Option<Query> {
    let mut parts = arg.split('~');
    let [window, outcome, workspace, action, cursor] =
        [(); 5].map(|()| parts.next().filter(|part| !part.is_empty()));

    if parts.next().is_some() {
        return None;
    }

    let since = match window {
        None | Some("all") => None,
        Some(window) => Some(Millis::from(now_ms.saturating_sub(window_ms(window)?))),
    };
    let outcome = match outcome {
        None => None,
        Some(word) => Some(Outcome::ALL.into_iter().find(|one| one.word() == word)?),
    };
    let cursor = match cursor {
        None => None,
        Some(text) => Some(text.parse::<Cursor>().ok()?),
    };

    Some(Query {
        since,
        until: None,
        workspace: workspace.map(str::to_owned),
        action: action.map(str::to_owned),
        outcome,
        limit: Some(PAGE_ROWS),
        cursor,
    })
}

fn window_ms(window: &str) -> Option<u64> {
    match window {
        "1h" => Some(HOUR_MS),
        "24h" => Some(24 * HOUR_MS),
        "7d" => Some(7 * 24 * HOUR_MS),
        _ => None,
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct Input {
    pub entries: Vec<Entry>,
    #[serde(default)]
    pub next: Option<String>,
    /// The newest entries of the whole log, which name what to filter by.
    #[serde(default)]
    pub recent: Vec<Entry>,
    /// The workspaces that exist.
    #[serde(default)]
    pub live: BTreeSet<String>,
}

#[must_use]
pub fn automation(input: Input) -> Automation {
    let named = |pick: fn(&Entry) -> Option<&String>| -> Vec<String> {
        input
            .recent
            .iter()
            .filter_map(pick)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .cloned()
            .collect()
    };
    let workspaces = named(|entry| entry.workspace.as_ref());
    let actions = named(|entry| Some(&entry.action));
    let rows = input
        .entries
        .into_iter()
        .map(|entry| row(entry, &input.live))
        .collect();

    Automation {
        rows,
        next: input.next,
        workspaces,
        actions,
    }
}

fn row(entry: Entry, live: &BTreeSet<String>) -> AutomationRow {
    AutomationRow {
        outcome: match entry.outcome {
            Outcome::Done => AutomationOutcome::Done,
            Outcome::Failed => AutomationOutcome::Failed,
            Outcome::Skipped => AutomationOutcome::Skipped,
            Outcome::NoOp => AutomationOutcome::NoOp,
        },
        live: entry.workspace.as_ref().is_some_and(|ws| live.contains(ws)),
        url: entry.target.as_deref().and_then(pr_url),
        id: entry.id,
        at: entry.at,
        first: entry.first,
        count: entry.count,
        trigger: entry.trigger,
        action: entry.action,
        ws: entry.workspace,
        target: entry.target,
        reason: entry.reason,
    }
}

/// The PR page a `owner/name#number` target names.
fn pr_url(target: &str) -> Option<String> {
    // a watch nudge names its workspace first
    let target = target.rsplit_once(':').map_or(target, |(_, pr)| pr);
    let (slug, number) = target.split_once('#')?;
    let (owner, name) = slug.split_once('/')?;
    let plain = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    };
    let number = number.parse::<u64>().ok()?;

    (plain(owner) && plain(name))
        .then(|| format!("https://github.com/{owner}/{name}/pull/{number}"))
}

#[cfg(test)]
mod tests {
    type Expected = (
        Option<u64>,
        Option<&'static str>,
        Option<&'static str>,
        Option<&'static str>,
    );

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::everything("", Some((None, None, None, None)))]
    #[case::narrowed("1h~failed~w1~merge", Some((Some(6_400_000), Some("failed"), Some("w1"), Some("merge"))))]
    #[case::all_time("all~~~", Some((None, None, None, None)))]
    #[case::bad_window("2h", None)]
    #[case::bad_outcome("~broken", None)]
    #[case::bad_cursor("~~~~nope", None)]
    #[case::too_many("~~~~~", None)]
    fn a_path_names_its_filters(#[case] arg: &str, #[case] expect: Option<Expected>) {
        let read = query(arg, 10_000_000);
        let got = read.as_ref().map(|query| {
            (
                query.since.map(u64::from),
                query.outcome.map(Outcome::word),
                query.workspace.as_deref(),
                query.action.as_deref(),
            )
        });

        assert_eq!(got, expect);
    }

    #[rstest]
    #[case::pr("acme/app#12", Some("https://github.com/acme/app/pull/12"))]
    #[case::after_a_workspace("w1:acme/app#3", Some("https://github.com/acme/app/pull/3"))]
    #[case::no_slug("#12", None)]
    #[case::not_a_pr("cargo", None)]
    #[case::odd_slug("a c/app#1", None)]
    fn only_a_slug_and_number_links_a_pr(#[case] target: &str, #[case] expect: Option<&str>) {
        assert_eq!(pr_url(target).as_deref(), expect);
    }
}
