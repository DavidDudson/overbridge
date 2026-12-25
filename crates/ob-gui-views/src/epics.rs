use std::collections::BTreeSet;

use ob_proto::gui::{EpicProgress, WorkRow, Worklist};

use crate::worklist::{Row, epic_text};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpicHead {
    pub key: String,
    pub title: String,
    pub summary: String,
    pub open: bool,
    pub before: usize,
}

pub(crate) fn epic_key(work: &WorkRow) -> &str {
    work.epic
        .as_deref()
        .filter(|key| !key.is_empty())
        .unwrap_or_else(|| epic_text(work))
}

fn summary(progress: Option<EpicProgress>, need_you: usize) -> String {
    let need = if need_you == 1 {
        "1 needs you".to_owned()
    } else {
        format!("{need_you} need you")
    };

    match progress {
        Some(EpicProgress { done, total }) => format!("{done} of {total} done, {need}"),
        None => need,
    }
}

pub(crate) fn grouped<'model>(
    list: &Worklist,
    rows: Vec<Row<'model>>,
    folded: &BTreeSet<String>,
    needs_you: &BTreeSet<String>,
) -> (Vec<Row<'model>>, Vec<EpicHead>) {
    let mut groups: Vec<(&str, Vec<Row<'model>>)> = Vec::new();
    for row in rows {
        let key = epic_key(row.work);
        match groups.iter_mut().find(|(found, _)| *found == key) {
            Some((_, members)) => members.push(row),
            None => groups.push((key, vec![row])),
        }
    }
    groups.sort_by_key(|(key, _)| key.is_empty());

    let mut shown = Vec::new();
    let mut heads = Vec::new();
    for (key, members) in groups {
        let all = || list.rows.iter().filter(|work| epic_key(work) == key);
        let title = all()
            .map(epic_text)
            .find(|text| !text.is_empty())
            .unwrap_or("No epic");
        let waiting = all()
            .filter(|work| needs_you.contains(&work.url) || needs_you.contains(&work.id))
            .count();
        let open = !folded.contains(key);
        heads.push(EpicHead {
            key: key.to_owned(),
            title: title.to_owned(),
            summary: summary(all().find_map(|work| work.epic_progress), waiting),
            open,
            before: shown.len(),
        });
        if open {
            shown.extend(members);
        }
    }

    (shown, heads)
}
