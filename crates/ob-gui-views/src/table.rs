use ob_gui_api::{Key, KeyOutcome, Modifiers, Resource, Token, key_name};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Number,
    /// A check's command, drawn after its icon; the cell's token is the icon's colour.
    Check,
    /// A number of a machine resource, headed with its icon.
    Resource(Resource),
}

impl Kind {
    #[must_use]
    pub const fn resource(self) -> Option<Resource> {
        match self {
            Self::Resource(resource) => Some(resource),
            Self::Text | Self::Number | Self::Check => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    pub title: &'static str,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Value {
    Number(u64),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub value: Option<Value>,
    pub text: String,
    pub token: Token,
    /// What the text stands for, shown on hover and matched by a filter.
    pub hover: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub column: usize,
    pub descending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    pub sort: Option<Sort>,
    pub selected: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableState {
    sort: Option<Sort>,
    selected: Option<String>,
}

impl TableState {
    #[must_use]
    pub fn table(&self, columns: &[Column], mut rows: Vec<Row>) -> Table {
        if let Some(sort) = self.sort {
            rows.sort_by(|left, right| compare(left, right, sort));
        }
        let selected = self
            .selected
            .as_ref()
            .and_then(|id| rows.iter().position(|row| row.id == *id));

        Table {
            columns: columns.to_vec(),
            rows,
            sort: self.sort,
            selected,
        }
    }

    #[must_use]
    pub const fn sort(&self) -> Option<Sort> {
        self.sort
    }

    pub fn select(&mut self, id: impl Into<String>) {
        self.selected = Some(id.into());
    }

    pub fn deselect(&mut self) {
        self.selected = None;
    }

    pub const fn sort_descending(&mut self, column: usize) {
        self.sort = Some(Sort {
            column,
            descending: true,
        });
    }

    pub fn sort_by(&mut self, columns: &[Column], column: usize) {
        let Some(picked) = columns.get(column) else {
            return;
        };
        let descending = match self.sort {
            Some(sort) if sort.column == column => !sort.descending,
            _ => matches!(picked.kind, Kind::Number | Kind::Resource(_)),
        };
        self.sort = Some(Sort { column, descending });
    }

    pub fn key(&mut self, key: &Key, table: &Table) -> KeyOutcome {
        let shifted = key.modifiers.contains(Modifiers::SHIFT);
        let name = match key_name(key).as_str() {
            "," if shifted => "<".to_owned(),
            "." if shifted => ">".to_owned(),
            other => other.to_owned(),
        };
        let last = table.rows.len().saturating_sub(1);
        match name.as_str() {
            "j" | "down" => self.select_at(
                table,
                table
                    .selected
                    .map_or(0, |at| at.saturating_add(1).min(last)),
            ),
            "k" | "up" => {
                let above = table.selected.map_or(0, |at| at.saturating_sub(1));
                self.select_at(table, above);
            }
            "g" => self.select_at(table, 0),
            "G" => self.select_at(table, last),
            "<" => self.step_column(&table.columns, false),
            ">" => self.step_column(&table.columns, true),
            "S" => {
                if let Some(sort) = self.sort.as_mut() {
                    sort.descending = !sort.descending;
                }
            }
            _ => return KeyOutcome::Ignored,
        }

        KeyOutcome::Consumed
    }

    fn select_at(&mut self, table: &Table, at: usize) {
        if let Some(row) = table.rows.get(at) {
            self.selected = Some(row.id.clone());
        }
    }

    fn step_column(&mut self, columns: &[Column], forward: bool) {
        let last = columns.len().saturating_sub(1);
        let next = match (self.sort, forward) {
            (None, false) => last,
            (Some(sort), false) => sort.column.checked_sub(1).unwrap_or(last),
            (Some(sort), true) if sort.column < last => sort.column.saturating_add(1),
            (_, true) => 0,
        };
        self.sort_by(columns, next);
    }
}

fn compare(left: &Row, right: &Row, sort: Sort) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    let value = |row: &Row| {
        row.cells
            .get(sort.column)
            .and_then(|cell| cell.value.clone())
    };
    match (value(left), value(right)) {
        (Some(left), Some(right)) if sort.descending => right.cmp(&left),
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const COLUMNS: [Column; 2] = [
        Column {
            title: "name",
            kind: Kind::Text,
        },
        Column {
            title: "runs",
            kind: Kind::Number,
        },
    ];

    fn row(name: &str, runs: Option<u64>) -> Row {
        let cell = |value, text: &str| Cell {
            value,
            text: text.to_owned(),
            token: Token::Ink,
            hover: None,
        };

        Row {
            id: name.to_owned(),
            cells: vec![
                cell(Some(Value::Text(name.to_owned())), name),
                cell(runs.map(Value::Number), ""),
            ],
        }
    }

    fn rows() -> Vec<Row> {
        vec![
            row("beta", Some(2)),
            row("none", None),
            row("alpha", Some(9)),
        ]
    }

    fn press(state: &mut TableState, name: &str, shift: bool) -> Table {
        let key = Key {
            name: name.to_owned(),
            modifiers: if shift {
                Modifiers::SHIFT
            } else {
                Modifiers::NONE
            },
        };
        let shown = state.table(&COLUMNS, rows());
        assert_eq!(state.key(&key, &shown), KeyOutcome::Consumed, "{name}");

        state.table(&COLUMNS, rows())
    }

    fn names(table: &Table) -> Vec<&str> {
        table.rows.iter().map(|row| row.id.as_str()).collect()
    }

    #[test]
    fn the_sort_keys_order_both_ways_with_missing_values_last() {
        let mut state = TableState::default();
        let cases = [
            (".", true, ["alpha", "beta", "none"]),
            (">", false, ["alpha", "beta", "none"]),
            ("s", true, ["beta", "alpha", "none"]),
            ("<", false, ["alpha", "beta", "none"]),
            ("s", true, ["none", "beta", "alpha"]),
        ];

        for (name, shift, expect) in cases {
            let shown = press(&mut state, name, shift);

            assert_eq!(names(&shown), expect, "{name}");
        }
    }

    #[test]
    fn the_move_keys_pick_a_row_and_stop_at_the_ends() {
        let mut state = TableState::default();
        let cases = [
            ("j", false, 0),
            ("j", false, 1),
            ("g", true, 2),
            ("j", false, 2),
            ("k", false, 1),
            ("g", false, 0),
            ("k", false, 0),
        ];

        for (name, shift, expect) in cases {
            assert_eq!(
                press(&mut state, name, shift).selected,
                Some(expect),
                "{name}"
            );
        }
    }

    #[test]
    fn a_resource_column_sorts_largest_first_like_a_number() {
        let columns = [Column {
            title: "CPU",
            kind: Kind::Resource(Resource::Cpu),
        }];
        let mut state = TableState::default();

        state.sort_by(&columns, 0);

        assert_eq!(state.sort().map(|sort| sort.descending), Some(true));
    }

    #[test]
    fn the_selected_row_is_followed_across_a_sort_and_a_new_read() {
        let mut state = TableState::default();
        state.select("beta");
        state.sort_by(&COLUMNS, 1);

        let again = state.table(&COLUMNS, vec![row("beta", Some(50)), row("alpha", Some(9))]);
        let gone = state.table(&COLUMNS, vec![row("alpha", Some(9))]);

        assert_eq!((again.selected, gone.selected), (Some(0), None));
    }
}
