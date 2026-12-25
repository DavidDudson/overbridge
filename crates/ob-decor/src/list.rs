//! What a list draws from its decorators: each row's badges and fields, and the extra columns before the title.

use std::collections::HashMap;

use ob_termtext::{fit, text_width};

use crate::badge::{Badge, MAX_BADGES, fit_with_badges, painted_badges, plain_badges};
use crate::record::{Record, Row};

/// However many field names the decorators give.
pub const MAX_FIELD_COLUMNS: usize = 3;
const MAX_FIELD_COLS: usize = 16;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowDecor {
    pub badges: Vec<Badge>,
    pub fields: Vec<(String, String)>,
}

impl RowDecor {
    fn has(&self, name: &str) -> bool {
        self.fields.iter().any(|(have, _)| have == name)
    }

    fn field(&self, name: &str) -> &str {
        self.fields
            .iter()
            .find(|(have, _)| have == name)
            .map_or("", |(_, text)| text.as_str())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListDecor {
    pub rows: HashMap<String, RowDecor>,
    pub columns: Vec<String>,
}

impl ListDecor {
    fn add(&mut self, key: &str, row: &Row) {
        let entry = self.rows.entry(key.to_owned()).or_default();
        entry.badges.extend(row.badges.iter().cloned());
        entry.badges.truncate(MAX_BADGES);

        for (name, text) in &row.fields {
            if !entry.has(name) {
                entry.fields.push((name.clone(), text.clone()));
            }
        }

        for (name, _) in &row.fields {
            self.name_column(name);
        }
    }

    fn name_column(&mut self, name: &str) {
        if self.columns.len() < MAX_FIELD_COLUMNS && !self.columns.iter().any(|have| have == name) {
            self.columns.push(name.to_owned());
        }
    }
}

/// Config order: badges add up to the most a row keeps, the first value of a field stays, and columns follow first appearance.
#[must_use]
pub fn list_decor(records: &[&Record]) -> ListDecor {
    let mut decor = ListDecor::default();

    for record in records {
        for (key, row) in &record.rows {
            decor.add(key, row);
        }
    }

    decor
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldColumn {
    pub name: String,
    pub width: usize,
}

/// Each as wide as its name or widest value while the title keeps `min_title`; the last columns give way first.
#[must_use]
pub fn field_columns(decor: Option<&ListDecor>, room: usize, min_title: usize) -> Vec<FieldColumn> {
    let Some(decor) = decor else {
        return Vec::new();
    };
    let mut columns: Vec<FieldColumn> = decor
        .columns
        .iter()
        .map(|name| {
            let widest = decor
                .rows
                .values()
                .map(|row| text_width(row.field(name)))
                .fold(text_width(name), usize::max);

            FieldColumn {
                name: name.clone(),
                width: widest.min(MAX_FIELD_COLS),
            }
        })
        .collect();
    let allowed = room.saturating_sub(min_title);

    while columns.iter().fold(0_usize, |sum, column| {
        sum.saturating_add(column.width).saturating_add(1)
    }) > allowed
        && columns.pop().is_some()
    {}

    columns
}

/// Each followed by a space.
#[must_use]
pub fn field_header(columns: &[FieldColumn]) -> String {
    let mut out = String::new();

    for column in columns {
        out.push_str(&fit(&column.name, column.width));
        out.push(' ');
    }

    out
}

/// Each followed by a space.
#[must_use]
pub fn field_cells(columns: &[FieldColumn], decor: Option<&RowDecor>) -> String {
    let mut out = String::new();

    for column in columns {
        let text = decor.map_or("", |row| row.field(&column.name));
        out.push_str(&fit(text, column.width));
        out.push(' ');
    }

    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleCell {
    pub title: String,
    pub badges: Vec<Badge>,
    pub pad: String,
}

/// Badges are cut first.
#[must_use]
pub fn title_cell(title: &str, badges: &[Badge], width: usize) -> TitleCell {
    if badges.is_empty() {
        return TitleCell {
            title: fit(title, width),
            badges: Vec::new(),
            pad: String::new(),
        };
    }
    let fitted = fit_with_badges(title, badges, width);

    TitleCell {
        title: fitted.text,
        badges: fitted.badges,
        pad: fitted.pad,
    }
}

/// Plain for a selected (inverse) or dimmed row.
#[must_use]
pub fn plain_cell(cell: &TitleCell) -> String {
    format!("{}{}{}", cell.title, plain_badges(&cell.badges), cell.pad)
}

#[must_use]
pub fn painted_tail(cell: &TitleCell) -> String {
    format!("{}{}", painted_badges(&cell.badges), cell.pad)
}
