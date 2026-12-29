use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
    relative, rgb,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::{WORK_GROUP_FOLD, WORK_SELECT, WORK_SORT};
use ob_gui_api::metrics::{size, space};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{GroupHead, Mark, Span, TableHead, WorkLine, WorkTable};

use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::lines_view;
use crate::lucide::Lucide;

type OnFold = Rc<dyn Fn(&str, &mut Window, &mut App)>;

pub(crate) struct Clicks<S, F, P> {
    pub(crate) sort: S,
    pub(crate) fold: F,
    pub(crate) select: P,
}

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

fn group_heading(head: &GroupHead, theme: &Theme, fold: OnFold) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let key = head.key.clone();
    let chevron = if head.open {
        Lucide::ChevronDown
    } else {
        Lucide::ChevronRight
    };

    div()
        .id(SharedString::from(format!("work-group-{key}")))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .px(px(f32::from(space::S6)))
        .border_b_1()
        .border_color(paint(Token::Line))
        .clickable(theme)
        .on_press(WORK_GROUP_FOLD, move |_, window, cx| fold(&key, window, cx))
        .child(
            Icon::new(chevron)
                .with_size(px(f32::from(size::ICON)))
                .text_color(paint(Token::InkMuted)),
        )
        .child(
            div()
                .text_color(paint(Token::InkBright))
                .child(head.title.clone()),
        )
        .children((head.key != head.title && !head.key.is_empty()).then(|| {
            div()
                .text_color(paint(Token::InkMuted))
                .child(head.key.clone())
        }))
        .child(div().flex_1())
        .child(
            div()
                .text_color(paint(Token::InkMuted))
                .child(head.summary.clone()),
        )
        .into_any_element()
}

fn insert_headings(body: &mut Vec<AnyElement>, groups: &[GroupHead], theme: &Theme, fold: &OnFold) {
    for head in groups.iter().rev() {
        body.insert(head.before, group_heading(head, theme, Rc::clone(fold)));
    }
}

fn cell(share: f32) -> Div {
    div()
        .w(relative(share))
        .px(px(f32::from(space::S6)))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
}

fn head_row(
    heads: &[TableHead],
    widths: &[f32],
    theme: &Theme,
    sort: &Rc<impl Fn(&'static str, &mut Window, &mut App) + 'static>,
) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .flex()
        .flex_none()
        .border_b_1()
        .border_color(paint(Token::Line))
        .children(
            heads
                .iter()
                .zip(widths)
                .enumerate()
                .map(|(index, (head, share))| {
                    let sort = Rc::clone(sort);
                    let id = head.id;
                    let ink = if head.sorted.is_some() {
                        Token::InkBright
                    } else {
                        Token::InkMuted
                    };
                    cell(*share)
                        .id(SharedString::from(format!("work-head-{index}")))
                        .text_color(paint(ink))
                        .clickable(theme)
                        .on_press(WORK_SORT, move |_, window, cx| sort(id, window, cx))
                        .child(title(head))
                }),
        )
}

fn work_row(work: &WorkLine, theme: &Theme, widths: &[f32], title_at: Option<usize>) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let span = |span: &Span| {
        let mark = (span.mark == Some(Mark::Silenced)).then(|| {
            Icon::new(Lucide::BellOff)
                .with_size(px(f32::from(size::ICON)))
                .text_color(paint(Token::InkMuted))
        });
        (
            mark,
            div().text_color(paint(span.token)).child(span.text.clone()),
        )
    };
    let (row, badges) = (&work.line, &work.badges);
    let background = if row.selected {
        Token::Selected
    } else {
        Token::Deck
    };

    div().flex().flex_none().bg(paint(background)).children(
        row.spans
            .iter()
            .zip(widths)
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
}

pub(crate) fn work_table(
    table: &WorkTable,
    theme: &Theme,
    scroll: &ScrollHandle,
    clicks: Clicks<
        impl Fn(&'static str, &mut Window, &mut App) + 'static,
        impl Fn(&str, &mut Window, &mut App) + 'static,
        impl Fn(usize, &mut Window, &mut App) + 'static,
    >,
) -> AnyElement {
    let sort = Rc::new(clicks.sort);
    let fold: OnFold = Rc::new(clicks.fold);
    let select = Rc::new(clicks.select);
    let widths = shares(&table.heads);
    let head = head_row(&table.heads, &widths, theme, &sort);
    let title_at = table.heads.iter().position(|head| head.id == "title");
    let row = |(index, work): (usize, &WorkLine)| {
        let select = Rc::clone(&select);
        work_row(work, theme, &widths, title_at)
            .id(("work-row", index))
            .clickable_unless(work.line.selected, theme)
            .on_press(WORK_SELECT, move |_, window, cx| select(index, window, cx))
    };

    let mut body: Vec<AnyElement> = table
        .rows
        .iter()
        .enumerate()
        .map(|line| row(line).into_any_element())
        .collect();
    insert_headings(&mut body, &table.groups, theme, &fold);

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
                .children(body),
        )
        .child(lines_view::listed(&table.below, theme))
        .into_any_element()
}
