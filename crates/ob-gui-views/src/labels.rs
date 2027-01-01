//! Workspace titles on screen: the read of `/view/labels` and the cells it renames.

use ob_proto::gui::Labels;

use crate::{
    key::plain,
    table::{Column, Row, Value},
};

/// The heading of a column of workspaces.
const WORKSPACE: &str = "Workspace";

/// The titles of a read, safe to draw. None when it does not parse.
#[must_use]
pub fn read_labels(body: &str) -> Option<Labels> {
    let read: Labels = serde_json::from_str(body).ok()?;

    Some(Labels {
        labels: read
            .labels
            .into_iter()
            .map(|(ws, title)| (ws, plain(&title)))
            .collect(),
    })
}

/// A workspace's title with its name, or the name alone, for a line with no hover.
pub(crate) fn named(labels: &Labels, ws: &str) -> String {
    let title = labels.of(ws);
    if title == ws {
        ws.to_owned()
    } else {
        format!("{title} ({ws})")
    }
}

/// Each workspace cell reading as its title, the name kept to hover.
pub(crate) fn titled(columns: &[Column], mut row: Row, labels: &Labels) -> Row {
    for (cell, _) in row
        .cells
        .iter_mut()
        .zip(columns)
        .filter(|(_, column)| column.title == WORKSPACE)
    {
        let title = labels.of(&cell.text);
        if title != cell.text {
            let title = title.to_owned();
            cell.value = Some(Value::Text(title.clone()));
            cell.hover = Some(std::mem::replace(&mut cell.text, title));
        }
    }

    row
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Token;
    use ob_proto::gui::perf::PerfMarks;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{
        perf_narrow::Narrow,
        table::{Cell, Kind},
    };

    const COLUMNS: [Column; 1] = [Column {
        title: WORKSPACE,
        kind: Kind::Text,
    }];

    fn of(ws: &str) -> Row {
        Row {
            id: ws.to_owned(),
            cells: vec![Cell {
                value: Some(Value::Text(ws.to_owned())),
                text: ws.to_owned(),
                token: Token::Ink,
                hover: None,
            }],
        }
    }

    #[test]
    fn a_workspace_cell_reads_as_its_title_and_is_found_by_its_name() {
        let labels = read_labels(r#"{"labels":{"w1":"Add dark mode"}}"#).expect("labels");
        let rows = ["w1", "w2"]
            .map(|ws| (titled(&COLUMNS, of(ws), &labels), PerfMarks::default()))
            .to_vec();
        let mut narrow = Narrow::default();
        "w1".clone_into(&mut narrow.query);

        let found: Vec<_> = narrow
            .apply(rows, false)
            .into_iter()
            .flat_map(|row| row.cells)
            .map(|cell| (cell.text, cell.hover))
            .collect();

        assert_eq!(found, [("Add dark mode".to_owned(), Some("w1".to_owned()))]);
        assert_eq!(named(&labels, "w1"), "Add dark mode (w1)");
        assert_eq!(named(&labels, "w2"), "w2");
    }
}
