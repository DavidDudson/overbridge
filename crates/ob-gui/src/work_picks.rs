use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, relative, rgb,
};
use ob_gui_api::metrics::space;
use ob_gui_api::{Theme, Token};
use ob_gui_views::{Mark, Picks, Span};

use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::lines_view;

pub(crate) struct PickActions<O, S> {
    pub(crate) open: O,
    pub(crate) start: S,
}

/// A failure goes to the error log instead of the card.
fn shown(span: &Span) -> bool {
    let failed = span.mark == Some(Mark::Fault);
    if failed {
        lines_view::fault(span.text.trim_start_matches("! "));
    }
    !failed
}

pub(crate) fn work_picks(
    picks: Picks,
    theme: &Theme,
    actions: PickActions<
        impl Fn(&str, &mut Window, &mut App) + 'static,
        impl Fn(&str, &str, &mut Window, &mut App) + 'static,
    >,
) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let open = Rc::new(actions.open);
    let start = Rc::new(actions.start);
    let line = paint(Token::Line);
    let row = move || {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(f32::from(space::S6)))
            .px(px(f32::from(space::S6)))
            .py(px(f32::from(space::S6)))
    };
    let heading = row()
        .child(
            div()
                .text_color(paint(Token::InkBright))
                .child("Pick up next"),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(paint(Token::InkMuted))
                .child(picks.summary),
        );
    let rows = picks.picks.into_iter().enumerate().map(|(index, pick)| {
        let open = Rc::clone(&open);
        let key = pick.key.clone();
        let title = div()
            .id(("work-pick", index))
            .w(relative(0.3))
            .flex_none()
            .truncate()
            .clickable(theme)
            .text_color(paint(Token::InkBright))
            .on_click(move |_, window, cx| open(&key, window, cx))
            .child(pick.title);
        let buttons = pick.start.into_iter().map(|offer| {
            let start = Rc::clone(&start);
            let key = pick.key.clone();

            let button = Button::new(
                format!("work-pick-start-{index}-{}", offer.repo),
                offer.label,
                theme,
            )
            .disabled(offer.starting)
            .on_click(move |_, window, cx| start(&key, &offer.repo, window, cx));

            div()
                .flex_none()
                .debug_selector(move || format!("work-pick-start-{index}"))
                .child(button)
        });

        row()
            .border_t_1()
            .border_color(line)
            .child(
                div()
                    .px(px(f32::from(space::S6)))
                    .border_1()
                    .border_color(line)
                    .text_color(paint(Token::InkBright))
                    .child(format!("{}", index.saturating_add(1))),
            )
            .child(div().text_color(paint(Token::InkMuted)).child(pick.id))
            .children(
                pick.priority
                    .map(|priority| div().text_color(paint(Token::Ink)).child(priority)),
            )
            .child(title)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(paint(Token::Ink))
                    .child(pick.why),
            )
            .children(pick.notes.into_iter().filter(shown).map(|span| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(paint(span.token))
                    .child(span.text)
            }))
            .children(buttons)
    });

    div()
        .flex()
        .flex_col()
        .flex_none()
        .m(px(f32::from(space::S6)))
        .border_1()
        .border_color(line)
        .child(heading)
        .children(rows)
        .into_any_element()
}
