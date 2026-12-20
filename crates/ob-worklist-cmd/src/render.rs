//! The Tickets list and the ticket detail as screen rows (`renderWorklist` and `renderDetail` of `src/worklist-run.ts`).

use std::collections::HashSet;

use ob_decor::{
    FieldColumn, ListDecor, field_cells, field_columns, field_header, painted_tail, plain_cell,
    title_cell,
};
use ob_termtext::{
    Color, bold, box_bottom, box_row, box_top, cell, colorize, dim, fit, inverse, strip_control,
    text_width,
};

use ob_worklist::{
    Ranked, SORT_COLUMNS, SortState, detail_lines, epic_cell, mark_cell, ready_label, sort_title,
    status_glyph,
};

/// The legend under the list: the keys of `Keyset.worklist` the pane names.
const LIST_LEGEND: &str = "j/k move   g/G ends   l detail   n start   o open   / filter   s sort   x silence   v frozen   r refresh   q quit";

/// The legend under a ticket's detail.
const DETAIL_LEGEND: &str = "n start in a workspace   o open in browser   esc back   q quit";

/// Rows the frame uses besides the item rows: top border, header, reasons, legend, bottom border.
pub(crate) const CHROME: usize = 5;

/// Rows the detail frame uses besides the facts: top border, legend, bottom border.
const DETAIL_CHROME: usize = 3;

/// Width of the epic column.
const EPIC_WIDTH: usize = 24;

/// Columns a row uses before the epic column: glyph, rank, ready, stream and item, with their gaps.
const ROW_PREFIX_WIDTH: usize = 35;

/// The narrowest title the epic column may leave.
const MIN_TITLE_WIDTH: usize = 20;

/// Columns the frame's sides and padding take from a row.
const SIDES: usize = 4;

/// Longest item key a row shows.
const KEY_WIDTH: usize = 14;

/// The bell-off mark before a silenced ticket's title.
const MUTED_ICON: &str = "\u{f009b}";

/// What the list draws beside its rows: where it scrolls to, how big it is, and the line under it.
#[derive(Debug, Clone, Copy)]
pub struct ListView<'a> {
    pub selected: usize,
    pub offset: usize,
    pub height: usize,
    pub width: usize,
    pub message: &'a str,
    /// What the last refresh failed with; the list on screen is the last good one.
    pub notes: &'a [String],
    pub filter: &'a str,
    pub now_ms: i64,
    /// The links of the silenced tickets.
    pub silenced: &'a HashSet<String>,
    /// The legend of the bindings the pane has, appended to its own.
    pub bound: &'a str,
    pub sort: Option<SortState>,
    /// What the decorators of the Tickets list said: columns before the title and badges after it.
    pub decor: Option<&'a ListDecor>,
}

struct Layout {
    inner: usize,
    has_epic: bool,
    fields: Vec<FieldColumn>,
}

fn layout_of(list: &[Ranked], width: usize, decor: Option<&ListDecor>) -> Layout {
    let inner = width.saturating_sub(SIDES);
    let room = ROW_PREFIX_WIDTH
        .saturating_add(EPIC_WIDTH)
        .saturating_add(1)
        .saturating_add(MIN_TITLE_WIDTH);
    // only Jira sets an epic, so a list without one keeps the width for titles
    let has_epic = list
        .iter()
        .any(|item| item.row.epic.as_ref().is_some_and(|epic| !epic.is_empty()))
        && inner >= room;

    // a decorator's columns take what the title can spare beyond MIN_TITLE_WIDTH, the last ones giving way first
    let fixed = ROW_PREFIX_WIDTH.saturating_add(if has_epic {
        EPIC_WIDTH.saturating_add(1)
    } else {
        0
    });
    let fields = field_columns(decor, inner.saturating_sub(fixed), MIN_TITLE_WIDTH);

    Layout {
        inner,
        has_epic,
        fields,
    }
}

fn header_line(layout: &Layout, sort: Option<SortState>) -> String {
    let mark =
        |label: &str, padded: &str, id: &str, last: bool| mark_cell(padded, label, sort, id, last);
    let epic = if layout.has_epic {
        format!("{} ", mark("epic", &fit("epic", EPIC_WIDTH), "epic", false))
    } else {
        String::new()
    };
    let header = format!(
        "{} {} {} {} {} {epic}{}{}",
        " ".repeat(2),
        mark("#", &format!("{:<3}", "#"), "rank", false),
        mark("ready", &format!("{:<5}", "ready"), "ready", false),
        mark("stream", &format!("{:<6}", "stream"), "stream", false),
        mark("item", &format!("{:<14}", "item"), "item", false),
        field_header(&layout.fields),
        mark("title", "title", "title", true),
    );

    box_row(&dim(&fit(&header, layout.inner)))
}

fn list_row(item: &Ranked, selected: bool, layout: &Layout, view: &ListView<'_>) -> String {
    let glyph = status_glyph(item, view.now_ms);
    let epic = if layout.has_epic {
        format!("{} ", fit(&epic_cell(item), EPIC_WIDTH))
    } else {
        String::new()
    };
    let key: String = item.key.chars().take(KEY_WIDTH).collect();
    let extra = view.decor.and_then(|decor| decor.rows.get(&item.key));
    let before = format!(
        "{} {:<3} {:<5} {:<6} {key:<14} {epic}{}",
        cell(glyph.icon, 2),
        item.rank,
        ready_label(item),
        format!("s{}", item.stream),
        field_cells(&layout.fields, extra),
        key = key,
    );
    let muted = view.silenced.contains(&item.row.url);
    let title = strip_control(&item.row.title);
    let title = if muted {
        format!("{MUTED_ICON} {title}")
    } else {
        title
    };

    if let Some(badges) = extra
        .map(|row| row.badges.as_slice())
        .filter(|list| !list.is_empty())
    {
        // a row with badges keeps them after its title, each in its own colour unless the row is selected or silenced
        let head = fit(&before, layout.inner.min(text_width(&before)));
        let titled = title_cell(
            &title,
            badges,
            layout.inner.saturating_sub(text_width(&head)),
        );
        let plain = format!("{head}{}", plain_cell(&titled));

        return box_row(&if selected {
            inverse(&plain)
        } else if muted {
            dim(&plain)
        } else {
            format!(
                "{}{}",
                colorize(&format!("{head}{}", titled.title), glyph.color),
                painted_tail(&titled)
            )
        });
    }
    let text = fit(&format!("{before}{title}"), layout.inner);

    box_row(&if selected {
        inverse(&text)
    } else if muted {
        dim(&text)
    } else {
        colorize(&text, glyph.color)
    })
}

/// The line under the list: the pane's message, the last good list's error, or the legend.
fn status_row(view: &ListView<'_>, inner: usize) -> String {
    let shown = if view.message.is_empty() {
        view.notes.first().map_or_else(String::new, |first| {
            let more = view.notes.len().saturating_sub(1);
            let tail = if more > 0 {
                format!(" (+{more} more)")
            } else {
                String::new()
            };

            format!("error: {first}{tail}; showing the last good list")
        })
    } else {
        view.message.to_owned()
    };

    if shown.starts_with("error: ") {
        return box_row(&colorize(&fit(&shown, inner), Color::Red));
    }

    if !shown.is_empty() {
        return box_row(&bold(&fit(&shown, inner)));
    }

    let legend = if view.bound.is_empty() {
        LIST_LEGEND.to_owned()
    } else {
        format!("{LIST_LEGEND}   {}", view.bound)
    };

    box_row(&dim(&fit(&legend, inner)))
}

/// The panel as screen rows: a table of ranked items with the selected row inverted, then the selected row's reasons and a legend.
#[must_use]
pub fn render_list(list: &[Ranked], view: &ListView<'_>) -> Vec<String> {
    let layout = layout_of(list, view.width, view.decor);
    let inner = layout.inner;
    let body = view.height.saturating_sub(CHROME).max(1);
    let by = sort_title(view.sort, &SORT_COLUMNS);
    let title = if by.is_empty() {
        "Tickets".to_owned()
    } else {
        format!("Tickets · {by}")
    };
    let mut rows = vec![box_top(&title, view.width), header_line(&layout, view.sort)];
    let visible: Vec<&Ranked> = list.iter().skip(view.offset).take(body).collect();

    for (at, item) in visible.iter().enumerate() {
        let chosen = view.offset.saturating_add(at) == view.selected;

        rows.push(list_row(item, chosen, &layout, view));
    }

    let empty = if view.filter.is_empty() {
        "nothing assigned to you".to_owned()
    } else {
        format!("nothing matches /{}", view.filter)
    };

    for at in visible.len()..body {
        rows.push(box_row(&if list.is_empty() && at == 0 {
            dim(&fit(&empty, inner))
        } else {
            fit("", inner)
        }));
    }

    let why = list.get(view.selected).map_or_else(String::new, |item| {
        format!("why: {}", item.reasons.join(", "))
    });

    rows.push(box_row(&fit(&why, inner)));
    rows.push(status_row(view, inner));
    rows.push(box_bottom(
        view.width,
        &if view.filter.is_empty() {
            format!("{} open", list.len())
        } else {
            format!("{} match /{}", list.len(), view.filter)
        },
        Color::Yellow,
    ));

    rows
}

/// The detail view as screen rows: the item's facts, then a legend.
#[must_use]
pub fn render_detail(
    item: &Ranked,
    all: &[Ranked],
    height: usize,
    width: usize,
    message: &str,
) -> Vec<String> {
    let inner = width.saturating_sub(SIDES);
    let body = height.saturating_sub(DETAIL_CHROME).max(1);
    let lines: Vec<String> = detail_lines(item, all).into_iter().take(body).collect();
    let mut rows = vec![box_top("Ticket", width)];

    rows.extend(lines.iter().map(|line| box_row(&fit(line, inner))));
    rows.extend((lines.len()..body).map(|_| box_row(&fit("", inner))));
    rows.push(box_row(&if message.is_empty() {
        dim(&fit(DETAIL_LEGEND, inner))
    } else {
        bold(&fit(message, inner))
    }));
    rows.push(box_bottom(width, &item.key, Color::Yellow));

    rows
}
