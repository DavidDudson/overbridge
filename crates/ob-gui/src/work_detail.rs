use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::control_ids::{
    WORK_DETAIL_JUMP, WORK_DETAIL_OPEN, WORK_DETAIL_READ, WORK_DETAIL_START,
};
use ob_gui_api::metrics::space;
use ob_gui_api::{Theme, Token};
use ob_gui_views::{Mark, WorkDetail};

use crate::click_log::Press as _;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::lines_view;

pub(crate) struct PanelActions<O, R, S, J> {
    pub(crate) open: O,
    pub(crate) read: R,
    pub(crate) start: S,
    pub(crate) jump: J,
}

pub(crate) fn work_detail(
    detail: WorkDetail,
    width: f32,
    theme: &Theme,
    actions: PanelActions<
        impl Fn(&str, &mut Window, &mut App) + 'static,
        impl Fn(&str, &mut Window, &mut App) + 'static,
        impl Fn(&str, &mut Window, &mut App) + Clone + 'static,
        impl Fn(&str, &mut Window, &mut App) + 'static,
    >,
) -> AnyElement {
    let PanelActions {
        open,
        read,
        start,
        jump,
    } = actions;
    let key = detail.key.clone();
    let reader = div().flex().child(
        Button::new("work-detail-read", "Read full screen", theme).on_press(
            WORK_DETAIL_READ,
            move |_, window, cx| {
                read(&key, window, cx);
            },
        ),
    );
    let single = detail.start.len() == 1;
    let starts = detail.start.into_iter().map(|offer| {
        let start = start.clone();
        let button = Button::new(
            format!("work-detail-start-{}", offer.repo),
            offer.label,
            theme,
        )
        .disabled(offer.starting)
        .on_press(WORK_DETAIL_START, move |_, window, cx| {
            start(&offer.repo, window, cx);
        });
        let button = if single {
            button.variant(Variant::Primary)
        } else {
            button
        };
        div().flex().child(button)
    });
    let jump = Rc::new(jump);
    let button = detail.link.map(|link| {
        div().flex().child(
            Button::new("work-detail-open", "Open in browser", theme).on_press(
                WORK_DETAIL_OPEN,
                move |_, window, cx| {
                    open(&link, window, cx);
                },
            ),
        )
    });

    div()
        .id(format!("work-detail-{}", detail.key))
        .flex()
        .flex_col()
        .flex_none()
        .w(px(width))
        .h_full()
        .overflow_y_scroll()
        .gap(px(f32::from(space::S6)))
        .p(px(f32::from(space::S6)))
        .border_l_1()
        .border_color(rgb(theme.color(Token::Line).hex()))
        .children(detail.lines.into_iter().enumerate().map(|(index, line)| {
            if line.span.mark == Some(Mark::Fault) {
                lines_view::fault(line.span.text.trim_start_matches("! "));
                return div().into_any_element();
            }
            let row = div()
                .flex_none()
                .text_color(rgb(theme.color(line.span.token).hex()))
                .child(line.span.text);
            let Some(key) = line.jump else {
                return row.into_any_element();
            };
            let jump = Rc::clone(&jump);

            row.id(("work-detail-row", index))
                .clickable(theme)
                .on_press(WORK_DETAIL_JUMP, move |_, window, cx| {
                    jump(&key, window, cx);
                })
                .into_any_element()
        }))
        .children(starts)
        .child(reader)
        .children(button)
        .into_any_element()
}
