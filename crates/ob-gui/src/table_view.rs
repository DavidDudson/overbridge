use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::{
    Theme, Token,
    metrics::{size, space},
};
use ob_gui_views::{Column, Kind, Table};

type OnColumn = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type OnRow = Rc<dyn Fn(&str, &mut Window, &mut App)>;

fn heading(column: Column, at: usize, table: &Table) -> String {
    match table.sort.filter(|sort| sort.column == at) {
        Some(sort) if sort.descending => format!("{} ▼", column.title),
        Some(_) => format!("{} ▲", column.title),
        None => column.title.to_owned(),
    }
}

fn cell(kind: Kind) -> gpui::Div {
    let base = div().px(px(f32::from(space::S8))).overflow_hidden();
    match kind {
        Kind::Text => base.flex_1().min_w(px(f32::from(size::TABLE_TEXT))),
        Kind::Number => base.w(px(f32::from(size::TABLE_NUMBER))).flex_none(),
    }
}

fn min_width(columns: &[Column]) -> f32 {
    columns
        .iter()
        .map(|column| match column.kind {
            Kind::Text => f32::from(size::TABLE_TEXT),
            Kind::Number => f32::from(size::TABLE_NUMBER),
        })
        .sum()
}

pub(crate) fn table(
    table: &Table,
    theme: &Theme,
    scroll: &ScrollHandle,
    on_column: impl Fn(usize, &mut Window, &mut App) + 'static,
    on_row: impl Fn(&str, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let on_column: OnColumn = Rc::new(on_column);
    let on_row: OnRow = Rc::new(on_row);
    let hull = paint(Token::Hull);
    let head = div()
        .flex()
        .flex_none()
        .min_h(px(f32::from(size::ROW)))
        .items_center()
        .border_b_1()
        .border_color(paint(Token::Line))
        .text_color(paint(Token::InkMuted))
        .children(table.columns.iter().enumerate().map(|(at, column)| {
            let on_column = Rc::clone(&on_column);
            cell(column.kind)
                .id(("table-column", at))
                .cursor_pointer()
                .hover(move |style| style.bg(hull))
                .on_click(move |_, window, cx| on_column(at, window, cx))
                .child(heading(*column, at, table))
        }));
    let rows = table.rows.iter().enumerate().map(|(at, row)| {
        let on_row = Rc::clone(&on_row);
        let id = row.id.clone();
        let selected = table.selected == Some(at);
        let fill = paint(if selected {
            Token::Selected
        } else {
            Token::Deck
        });
        div()
            .id(SharedString::from(format!("table-row-{}", row.id)))
            .flex()
            .flex_none()
            .h(px(f32::from(size::ROW)))
            .items_center()
            .bg(fill)
            .cursor_pointer()
            .hover(move |style| if selected { style } else { style.bg(hull) })
            .on_click(move |_, window, cx| on_row(&id, window, cx))
            .children(row.cells.iter().zip(&table.columns).map(|(value, column)| {
                cell(column.kind)
                    .whitespace_nowrap()
                    .text_color(paint(value.token))
                    .child(value.text.clone())
            }))
    });

    let body = div()
        .flex()
        .flex_col()
        .size_full()
        .min_w(px(min_width(&table.columns)))
        .child(head)
        .child(
            div()
                .id("table-rows")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .children(rows),
        );

    div()
        .id("table")
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_x_scroll()
        .child(body)
        .into_any_element()
}
