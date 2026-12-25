use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, relative, rgb,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{size, space};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{Mark, Span, TableHead, WorkLine, WorkTable};

use crate::lines_view;
use crate::lucide::Lucide;

fn shares(heads: &[TableHead]) -> Vec<f32> {
    let total: f32 = heads.iter().map(|head| f32::from(head.weight)).sum();

    heads
        .iter()
        .map(|head| f32::from(head.weight) / total)
        .collect()
}

fn title(head: &TableHead) -> String {
    match head.sorted {
        Some(true) => format!("{} ↓", head.label),
        Some(false) => format!("{} ↑", head.label),
        None => head.label.clone(),
    }
}

pub(crate) fn work_table(
    table: &WorkTable,
    theme: &Theme,
    scroll: &ScrollHandle,
    sort: impl Fn(&'static str, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let sort = Rc::new(sort);
    let widths = shares(&table.heads);
    let cell = |share: f32| {
        div()
            .w(relative(share))
            .px(px(f32::from(space::S6)))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
    };
    let head = div()
        .flex()
        .flex_none()
        .border_b_1()
        .border_color(paint(Token::Line))
        .children(
            table
                .heads
                .iter()
                .zip(&widths)
                .enumerate()
                .map(|(index, (head, share))| {
                    let sort = Rc::clone(&sort);
                    let id = head.id;
                    let ink = if head.sorted.is_some() {
                        Token::InkBright
                    } else {
                        Token::InkMuted
                    };
                    cell(*share)
                        .id(SharedString::from(format!("work-head-{index}")))
                        .text_color(paint(ink))
                        .hover(|style| style.bg(paint(Token::Hull)))
                        .on_click(move |_, window, cx| sort(id, window, cx))
                        .child(title(head))
                }),
        );
    let span = |span: &Span| {
        let mark = span.mark.map(|mark| match mark {
            Mark::Silenced => Icon::new(Lucide::BellOff)
                .with_size(px(f32::from(size::ICON)))
                .text_color(paint(Token::InkMuted)),
        });
        (
            mark,
            div().text_color(paint(span.token)).child(span.text.clone()),
        )
    };
    let title_at = table.heads.iter().position(|head| head.id == "title");
    let row = |work: &WorkLine| {
        let (row, badges) = (&work.line, &work.badges);
        let background = if row.selected {
            Token::Selected
        } else {
            Token::Deck
        };
        div().flex().flex_none().bg(paint(background)).children(
            row.spans
                .iter()
                .zip(&widths)
                .enumerate()
                .map(|(index, (cell_span, share))| {
                    let (mark, text) = span(cell_span);
                    let badges = badges.iter().filter(|_| Some(index) == title_at);
                    cell(*share)
                        .flex()
                        .items_center()
                        .gap(px(f32::from(space::S6)))
                        .child(text.min_w_0().overflow_hidden().text_ellipsis())
                        .children(mark)
                        .children(badges.map(|badge| {
                            div()
                                .flex_none()
                                .text_color(paint(badge.token))
                                .child(badge.text.clone())
                        }))
                }),
        )
    };

    div()
        .flex()
        .flex_col()
        .size_full()
        .px(px(f32::from(space::S6)))
        .child(lines_view::listed(&table.above, theme))
        .children((!table.heads.is_empty()).then_some(head))
        .child(
            div()
                .id("work-rows")
                .flex()
                .flex_col()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .children(table.rows.iter().map(row)),
        )
        .child(lines_view::listed(&table.below, theme))
        .into_any_element()
}
