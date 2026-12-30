//! What the Key changes panel says: the diff's risk marks, in the order they were written.

use ob_gui_diff::CodeRef;
use ob_proto::gui::Risk;

pub(crate) const READING: &str = "Reading the diff\u{2026}";
pub(crate) const NONE: &str = "No key changes marked";
pub(crate) const UNREAD: &str = "The diff could not be read, so the key changes are unknown";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) place: String,
    pub(crate) why: String,
    pub(crate) code: CodeRef,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Panel {
    Said(&'static str),
    Listed(Vec<Row>),
}

fn row(risk: &Risk) -> Row {
    let lines = risk
        .lines
        .and_then(|(start, end)| Some(usize::try_from(start).ok()?..=usize::try_from(end).ok()?));
    let range = lines.as_ref().map_or_else(String::new, |lines| {
        if lines.start() == lines.end() {
            format!(":{}", lines.start())
        } else {
            format!(":{}-{}", lines.start(), lines.end())
        }
    });
    let repo = if risk.repo.is_empty() {
        String::new()
    } else {
        format!("{}/", risk.repo)
    };

    Row {
        place: format!("{repo}{}{range}", risk.file),
        why: risk.why.clone(),
        code: CodeRef {
            repo: risk.repo.clone(),
            pr: None,
            path: risk.file.clone(),
            old: false,
            lines,
        },
    }
}

/// `empty` says why there may be no marks: the diff is unread, on its way or holds none.
pub(crate) fn panel(risks: &[Risk], empty: &'static str) -> Panel {
    match risks {
        [] => Panel::Said(empty),
        marked => Panel::Listed(marked.iter().map(row).collect()),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn risk(lines: Option<(u64, u64)>) -> Risk {
        Risk {
            repo: "app".to_owned(),
            file: "a.rs".to_owned(),
            lines,
            why: "the core".to_owned(),
        }
    }

    #[test]
    fn a_row_names_and_asks_for_its_range() {
        let marked = [Some((2, 5)), Some((3, 3)), None].map(risk);

        let Panel::Listed(rows) = panel(&marked, NONE) else {
            panic!("a marked change is listed");
        };

        assert_eq!(
            rows.iter()
                .map(|row| (row.place.as_str(), row.code.lines.clone()))
                .collect::<Vec<_>>(),
            [
                ("app/a.rs:2-5", Some(2..=5)),
                ("app/a.rs:3", Some(3..=3)),
                ("app/a.rs", None),
            ]
        );
    }

    #[test]
    fn an_empty_list_says_why() {
        assert_eq!(panel(&[], UNREAD), Panel::Said(UNREAD));
    }
}
