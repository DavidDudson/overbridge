use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::metrics::space;
use ob_gui_api::{Theme, Token};
use ob_gui_views::WorkDetail;

use crate::controls::button::{Button, Variant};

pub(crate) struct PanelActions<O, S, J> {
    pub(crate) open: O,
    pub(crate) start: S,
    pub(crate) jump: J,
}

pub(crate) fn work_detail(
    detail: WorkDetail,
    width: f32,
    theme: &Theme,
    actions: PanelActions<
        impl Fn(&str, &mut Window, &mut App) + 'static,
        impl Fn(&str, &mut Window, &mut App) + Clone + 'static,
        impl Fn(&str, &mut Window, &mut App) + 'static,
    >,
) -> AnyElement {
    let PanelActions { open, start, jump } = actions;
    let single = detail.start.len() == 1;
    let starts = detail.start.into_iter().map(|offer| {
        let start = start.clone();
        let button = Button::new(
            format!("work-detail-start-{}", offer.repo),
            offer.label,
            theme,
        )
        .disabled(offer.starting)
        .on_click(move |_, window, cx| start(&offer.repo, window, cx));
        let button = if single {
            button.variant(Variant::Primary).hint("n")
        } else {
            button
        };
        div().flex().child(button)
    });
    let jump = Rc::new(jump);
    let hull = rgb(theme.color(Token::Hull).hex());
    let button = detail.link.map(|link| {
        div().flex().child(
            Button::new("work-detail-open", "Open in browser", theme)
                .hint("o")
                .on_click(move |_, window, cx| open(&link, window, cx)),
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
            let row = div()
                .flex_none()
                .text_color(rgb(theme.color(line.span.token).hex()))
                .child(line.span.text);
            let Some(key) = line.jump else {
                return row.into_any_element();
            };
            let jump = Rc::clone(&jump);

            row.id(("work-detail-row", index))
                .cursor_pointer()
                .hover(move |style| style.bg(hull))
                .on_click(move |_, window, cx| jump(&key, window, cx))
                .into_any_element()
        }))
        .children(starts)
        .children(button)
        .into_any_element()
}
