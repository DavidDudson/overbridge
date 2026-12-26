use std::collections::BTreeSet;

use ob_proto::gui::{WorkRow, WorkStatus, Worklist};
use ob_worklist::key_of;

use crate::work_people::frees_total;
use crate::worklist::{Ready, ready_of};

const MOST_FREEING: usize = 3;

pub(crate) fn waiting_on<'a>(list: &'a Worklist, key: &str) -> Vec<&'a WorkRow> {
    let mut reached = BTreeSet::from([key.to_owned()]);
    let mut waiting = Vec::new();
    let mut grew = true;

    while grew {
        grew = false;
        for row in &list.rows {
            if matches!(row.status, WorkStatus::Done)
                || !row
                    .blocked_by
                    .iter()
                    .any(|blocker| reached.contains(blocker))
            {
                continue;
            }
            if reached.insert(key_of(row)) {
                waiting.push(row);
                grew = true;
            }
        }
    }

    waiting
}

pub(crate) fn frees_most(list: &Worklist) -> Vec<&WorkRow> {
    let mut rows: Vec<&WorkRow> = list
        .rows
        .iter()
        .filter(|row| frees_total(row) > 0 && ready_of(row) != Ready::No)
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(frees_total(row)));
    rows.truncate(MOST_FREEING);

    rows
}
