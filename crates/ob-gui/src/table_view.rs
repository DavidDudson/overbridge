use std::rc::Rc;

use crate::check_icon::check_icon;
use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::overlays::tooltip;
use crate::resource_icon::resource_label;
use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, ScrollHandle,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled, UniformListScrollHandle,
    Window, div, point, px, rgb, uniform_list,
};
use ob_gui_api::control_ids::{TABLE_ROW, TABLE_SORT};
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
        Kind::Text | Kind::Check => base.flex_1().min_w(px(f32::from(size::TABLE_TEXT))),
        Kind::Number => base.w(px(f32::from(size::TABLE_NUMBER))).flex_none(),
        Kind::Resource(_) => base.w(px(f32::from(size::TABLE_RESOURCE))).flex_none(),
    }
}

#[derive(Default)]
pub(crate) struct Scrolls {
    pub(crate) rows: ScrollHandle,
    pub(crate) list: UniformListScrollHandle,
    pub(crate) columns: ScrollHandle,
}

impl Scrolls {
    pub(crate) fn rewind(&self) {
        self.list.scroll_to_item(0, ScrollStrategy::Top);
        self.columns
            .set_offset(point(px(0.0), self.columns.offset().y));
    }
}

fn width(column: &Column) -> f32 {
    f32::from(match column.kind {
        Kind::Text | Kind::Check => size::TABLE_TEXT,
        Kind::Number => size::TABLE_NUMBER,
        Kind::Resource(_) => size::TABLE_RESOURCE,
    })
}

fn min_width(columns: &[Column]) -> f32 {
    columns.iter().map(width).sum()
}

fn pan_to(columns: &[Column], at: usize, panned: f32, viewport: f32) -> f32 {
    let left: f32 = columns.iter().take(at).map(width).sum();
    let right = left + columns.get(at).map_or(0.0, width);

    if viewport <= 0.0 {
        return panned;
    }

    panned.max(right - viewport).min(left)
}

pub(crate) fn reveal_column(scroll: &ScrollHandle, columns: &[Column], at: usize) {
    let viewport = f32::from(scroll.bounds().size.width);
    let offset = scroll.offset();
    let panned = pan_to(columns, at, -f32::from(offset.x), viewport);
    scroll.set_offset(point(px(-panned), offset.y));
}

pub(crate) fn one_axis<E: Styled>(mut scrolled: E) -> E {
    scrolled.style().restrict_scroll_to_axis = Some(true);
    scrolled
}

pub(crate) fn table(
    table: &Rc<Table>,
    theme: &Theme,
    scrolls: &Scrolls,
    on_column: impl Fn(usize, &mut Window, &mut App) + 'static,
    on_row: impl Fn(&str, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let on_column: OnColumn = Rc::new(on_column);
    let on_row: OnRow = Rc::new(on_row);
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
                .clickable(theme)
                .on_press(TABLE_SORT, move |_, window, cx| on_column(at, window, cx))
                .child(resource_label(
                    column.kind.resource(),
                    heading(*column, at, table),
                    theme,
                ))
        }));
    let columns = table.columns.clone();
    let fills = (paint(Token::Deck), paint(Token::Selected));
    let theme = theme.clone();
    let shown = Rc::clone(table);
    let rows = uniform_list("table-rows", table.rows.len(), move |range, _, _| {
        shown
            .rows
            .iter()
            .enumerate()
            .skip(range.start)
            .take(range.len())
            .map(|(at, row)| {
                let on_row = Rc::clone(&on_row);
                let id = row.id.clone();
                let selected = shown.selected == Some(at);
                div()
                    .id(SharedString::from(format!("table-row-{}", row.id)))
                    .debug_selector(|| format!("table-row-{at}"))
                    .flex()
                    .flex_none()
                    .w_full()
                    .h(px(f32::from(size::ROW)))
                    .items_center()
                    .bg(if selected { fills.1 } else { fills.0 })
                    .clickable_unless(selected, &theme)
                    .on_press(TABLE_ROW, move |_, window, cx| on_row(&id, window, cx))
                    .children(row.cells.iter().zip(&columns).enumerate().map(
                        |(at, (value, column))| {
                            let base = cell(column.kind).whitespace_nowrap();
                            let paint = |token: Token| rgb(theme.color(token).hex());
                            let drawn = match column.kind {
                                Kind::Check => base
                                    .flex()
                                    .items_center()
                                    .gap(px(f32::from(space::S6)))
                                    .text_color(paint(Token::Ink))
                                    .child(check_icon(
                                        &value.text,
                                        size::CHECK_ICON,
                                        value.token,
                                        &theme,
                                    ))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(value.text.clone()),
                                    ),
                                Kind::Text | Kind::Number | Kind::Resource(_) => base
                                    .text_color(paint(value.token))
                                    .child(value.text.clone()),
                            };

                            tooltip::over(drawn, ("table-cell", at), value.hover.as_deref(), &theme)
                        },
                    ))
            })
            .collect()
    })
    .flex_1()
    .min_h_0()
    .track_scroll(&scrolls.list);

    let body = div()
        .flex()
        .flex_col()
        .size_full()
        .min_w(px(min_width(&table.columns)))
        .child(head)
        .child(one_axis(rows));

    one_axis(
        div()
            .id("table")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_x_scroll()
            .track_scroll(&scrolls.columns)
            .child(body),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui::{Context, IntoElement, Render, TestAppContext};
    use ob_gui_views::{TableRow, TableState};

    use super::*;

    struct Host(Rc<Table>, Scrolls);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            div().flex().flex_col().h(px(200.0)).child(table(
                &self.0,
                &Theme::darcula(),
                &self.1,
                |_, _, _| {},
                |_, _, _| {},
            ))
        }
    }

    #[gpui::test]
    fn only_the_rows_in_view_are_built(cx: &mut TestAppContext) {
        let rows = (0..500)
            .map(|at| TableRow {
                id: at.to_string(),
                cells: Vec::new(),
            })
            .collect();
        let shown = Rc::new(TableState::default().table(&[], rows));
        let (_, cx) = cx.add_window_view(|_, _| Host(shown, Scrolls::default()));

        let built = ["table-row-0", "table-row-499"].map(|row| cx.debug_bounds(row).is_some());

        assert_eq!(built, [true, false]);
    }

    #[test]
    fn a_column_off_either_edge_is_panned_into_view() {
        let text = Column {
            title: "",
            kind: Kind::Text,
        };
        let number = Column {
            title: "",
            kind: Kind::Number,
        };
        let columns = [text, number, number, number];

        let panned = [(3, 0.0), (1, 200.0), (2, 50.0)]
            .map(|(at, panned)| pan_to(&columns, at, panned, 300.0));

        assert_eq!(panned, [132.0, 144.0, 50.0]);
    }

    #[test]
    fn a_table_not_yet_laid_out_is_not_panned() {
        let number = Column {
            title: "",
            kind: Kind::Number,
        };

        assert_eq!(pan_to(&[number; 3], 2, 0.0, 0.0), 0.0);
    }
}
