use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::metrics::{radius, size, space};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{RequestButton, RequestSections, ViewLine};

use crate::controls::button::{Button, Variant};
use crate::fonts;
use crate::lines_view;

pub(crate) type OnPress = Rc<dyn Fn(&'static str, &mut Window, &mut App)>;

const CARD: usize = 0;

// Approval is offered only for a card the user can see whole, so this reads the last painted bounds.
pub(crate) fn card_in_view(scroll: &ScrollHandle) -> bool {
    let view = scroll.bounds();

    scroll.bounds_for_item(CARD).is_some_and(|card| {
        let moved = f32::from(scroll.offset().y);

        f32::from(card.top()) + moved >= f32::from(view.top())
            && f32::from(card.bottom()) + moved <= f32::from(view.bottom())
    })
}

pub(crate) fn panel(
    sections: &RequestSections,
    theme: &Theme,
    scroll: &ScrollHandle,
    on_press: &OnPress,
) -> AnyElement {
    let card = lines(&sections.card, theme)
        .p(px(f32::from(space::S6)))
        .border_1()
        .border_color(rgb(theme.color(Token::Line).hex()))
        .rounded(px(f32::from(radius::CONTROL)));
    let buttons = div()
        .flex()
        .flex_none()
        .flex_wrap()
        .gap(px(f32::from(space::S6)))
        .children(sections.buttons.iter().enumerate().map(|(at, offered)| {
            div()
                .debug_selector(move || format!("request-button-{at}"))
                .child(button(at, *offered, theme, on_press))
        }));

    div()
        .id("requests-panel")
        .size_full()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S6)))
        .p(px(f32::from(size::DRAWER_PAD)))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .child(card)
        .child(buttons)
        .child(lines(&sections.prompt, theme))
        .child(lines(&sections.script, theme))
        .child(lines(&sections.queue, theme))
        .child(lines(&sections.decided, theme))
        .into_any_element()
}

fn button(at: usize, offered: RequestButton, theme: &Theme, on_press: &OnPress) -> Button {
    let press = Rc::clone(on_press);
    let hint = match offered.key {
        "escape" => "esc",
        "N" => "shift-n",
        key => key,
    };
    let variant = if at == 0 {
        Variant::Primary
    } else {
        Variant::Secondary
    };

    Button::new(("request-button", at), offered.label, theme)
        .variant(variant)
        .hint(hint)
        .on_click(move |event, window, cx| {
            if event.click_count() <= 1 {
                press(offered.key, window, cx);
            }
        })
}

fn lines(rows: &[ViewLine], theme: &Theme) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .flex()
        .flex_none()
        .flex_col()
        .font_family(fonts::MONO)
        .children(
            rows.iter()
                .filter(|row| !lines_view::kept_off(row))
                .map(|row| {
                    let last = row.spans.len().saturating_sub(1);

                    div()
                        .flex()
                        .flex_none()
                        .gap(px(f32::from(space::S6)))
                        .children(row.spans.iter().enumerate().map(|(at, span)| {
                            let run = div().text_color(paint(span.token)).child(span.text.clone());
                            if at == last {
                                run.flex_1().min_w_0()
                            } else {
                                run.flex_none()
                            }
                        }))
                        .min_h(px(f32::from(size::ICON)))
                }),
        )
}
