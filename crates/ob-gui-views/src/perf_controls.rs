//! The Button use table: every control of the registry, joined to the clicks obd counted.

use std::collections::BTreeSet;

use ob_gui_api::Token;
use ob_gui_api::control_ids::{self, ControlId};
use ob_proto::gui::perf::{Perf, PerfControl};

use crate::perf_history::{age, now};
use crate::table::{Cell, Column, Kind, Row, Value};

pub(crate) const COLUMNS: [Column; 4] = [
    Column {
        title: "Control",
        kind: Kind::Text,
    },
    Column {
        title: "Screen",
        kind: Kind::Text,
    },
    Column {
        title: "Clicks",
        kind: Kind::Number,
    },
    Column {
        title: "Last used",
        kind: Kind::Number,
    },
];

#[derive(Debug, PartialEq, Eq)]
struct Use<'a> {
    id: &'a str,
    screen: &'a str,
    count: i64,
    last_ms: Option<i64>,
}

/// One entry per control and screen, and one with no screen for a control never clicked, least used first. Clicks of an id
/// no longer in `ids` are left out.
fn uses<'a>(ids: &[ControlId], clicked: &'a [PerfControl]) -> Vec<Use<'a>> {
    let known: BTreeSet<&str> = ids.iter().map(|id| id.as_str()).collect();
    let seen: BTreeSet<&str> = clicked.iter().map(|row| row.id.as_str()).collect();
    let never = known.difference(&seen).map(|id| Use {
        id,
        screen: "-",
        count: 0,
        last_ms: None,
    });
    let used = clicked
        .iter()
        .filter(|row| known.contains(row.id.as_str()))
        .map(|row| Use {
            id: &row.id,
            screen: &row.screen,
            count: row.count,
            last_ms: Some(row.last_ms),
        });
    let mut out: Vec<Use<'a>> = never.chain(used).collect();
    out.sort_by_key(|found| (found.count, found.last_ms, found.id, found.screen));

    out
}

/// No rows when the server could not count clicks, so a failure never reads as unused.
pub(crate) fn rows(perf: &Perf) -> Vec<Row> {
    let at = perf.controls_at.unwrap_or_else(|| now(perf));

    perf.controls.as_deref().map_or_else(Vec::new, |clicked| {
        uses(control_ids::ALL, clicked)
            .iter()
            .map(|found| row(found, at))
            .collect()
    })
}

fn row(found: &Use<'_>, at: i64) -> Row {
    let text = |text: &str| {
        let text: String = text.chars().filter(|ch| !ch.is_control()).collect();

        Cell {
            value: Some(Value::Text(text.clone())),
            text,
            token: Token::Ink,
            hover: None,
        }
    };
    let number = |value: i64, shown: String| Cell {
        value: Some(Value::Number(u64::try_from(value).unwrap_or(0))),
        text: shown,
        token: Token::InkMuted,
        hover: None,
    };
    let last = found.last_ms.map_or_else(
        || number(0, "never".to_owned()),
        |last| number(last, age(at, last)),
    );

    Row {
        id: format!("{}\u{1f}{}", found.id, found.screen),
        cells: vec![
            text(found.id),
            text(found.screen),
            number(found.count, found.count.to_string()),
            last,
        ],
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::control_ids::{DIALOG_CANCEL, TAB_CLOSE};
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn clicked(id: &str, screen: &str, count: i64, last_ms: i64) -> PerfControl {
        PerfControl {
            id: id.to_owned(),
            screen: screen.to_owned(),
            count,
            last_ms,
        }
    }

    #[rstest]
    #[case::nothing_clicked(&[], &[("dialog.cancel", "-", 0, None), ("tab.close", "-", 0, None)])]
    #[case::never_clicked_comes_first(
        &[("tab.close", "fleet", 3, 50)],
        &[("dialog.cancel", "-", 0, None), ("tab.close", "fleet", 3, Some(50))],
    )]
    #[case::one_row_a_screen_least_used_first(
        &[("tab.close", "fleet", 9, 50), ("tab.close", "work", 1, 70), ("dialog.cancel", "fleet", 0, 10)],
        &[("dialog.cancel", "fleet", 0, Some(10)), ("tab.close", "work", 1, Some(70)), ("tab.close", "fleet", 9, Some(50))],
    )]
    #[case::a_removed_control_is_left_out(
        &[("gone.button", "fleet", 4, 50)],
        &[("dialog.cancel", "-", 0, None), ("tab.close", "-", 0, None)],
    )]
    fn every_control_is_listed_with_its_clicks(
        #[case] found: &[(&str, &str, i64, i64)],
        #[case] want: &[(&str, &str, i64, Option<i64>)],
    ) {
        let found: Vec<PerfControl> = found
            .iter()
            .map(|(id, screen, count, last)| clicked(id, screen, *count, *last))
            .collect();

        let got = uses(&[TAB_CLOSE, DIALOG_CANCEL], &found);

        let got: Vec<_> = got
            .iter()
            .map(|row| (row.id, row.screen, row.count, row.last_ms))
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn last_used_is_aged_from_when_the_clicks_were_read() {
        let mut perf: Perf = serde_json::from_str(include_str!(
            "../../../proto/fixtures/gui/gui-perf.full.json"
        ))
        .unwrap();
        perf.controls = Some(vec![clicked(TAB_CLOSE.as_str(), "fleet", 1, 1_000)]);
        perf.controls_at = Some(901_000);

        let got = rows(&perf);

        let row = got
            .iter()
            .find(|row| row.id.starts_with(TAB_CLOSE.as_str()))
            .unwrap();
        assert_eq!(row.cells.last().unwrap().text, "15m");
    }
}
