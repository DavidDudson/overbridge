use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::metrics::space;
use ob_gui_api::{Theme, Token};
use ob_gui_views::WorkDetail;

use crate::controls::button::{Button, Variant};

pub(crate) fn work_detail(
    detail: WorkDetail,
    width: f32,
    theme: &Theme,
    open: impl Fn(&str, &mut Window, &mut App) + 'static,
    start: impl Fn(&str, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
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
        .children(detail.lines.into_iter().map(|line| {
            div()
                .flex_none()
                .text_color(rgb(theme.color(line.token).hex()))
                .child(line.text)
        }))
        .children(starts)
        .children(button)
        .into_any_element()
}
