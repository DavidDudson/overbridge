//! The welcome's page: what the flow says, with its footer.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::control_ids::{WELCOME_BACK, WELCOME_NEXT, WELCOME_SKIP};
use ob_gui_api::metrics::{TextStyle, radius, space, text, welcome};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{WelcomeFlow, WelcomePage};

use crate::controls::button::{Button, Variant};
use crate::settings_view::space_px;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Skip,
    Back,
    Next,
}

pub(crate) type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App)>;

fn words(style: TextStyle, theme: &Theme, token: Token, text: impl Into<String>) -> Div {
    div()
        .text_size(px(f32::from(style.size)))
        .line_height(px(f32::from(style.line_height)))
        .font_weight(FontWeight(f32::from(style.weight)))
        .text_color(rgb(theme.color(token).hex()))
        .child(text.into())
}

fn features(page: WelcomePage, theme: &Theme) -> Div {
    div()
        .grid()
        .grid_cols(2)
        .gap(space_px(space::S12))
        .children(page.features().iter().map(|(name, says)| {
            div()
                .flex()
                .flex_col()
                .gap(space_px(space::S8))
                .p(space_px(space::S16))
                .border_1()
                .border_color(rgb(theme.color(Token::Line).hex()))
                .rounded(space_px(radius::CONTROL))
                .child(words(text::LABEL_STRONG, theme, Token::InkBright, *name))
                .child(words(text::READING, theme, Token::Ink, *says))
        }))
}

fn footer(flow: WelcomeFlow, theme: &Theme, on_act: &OnAct) -> Div {
    let button = |id: &'static str, label: &'static str, variant, control, act| {
        let on_act = Rc::clone(on_act);
        Button::new(id, label, theme)
            .variant(variant)
            .on_press(control, move |_, window, cx| on_act(act, window, cx))
    };
    let next = if flow.is_last() { "Finish" } else { "Next" };

    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .pt(space_px(space::S16))
        .border_t_1()
        .border_color(rgb(theme.color(Token::Line).hex()))
        .child(words(
            text::LABEL,
            theme,
            Token::InkMuted,
            "Skip: nothing changes",
        ))
        .child(
            div()
                .flex()
                .gap(space_px(space::S8))
                .child(button(
                    "welcome-skip",
                    "Skip",
                    Variant::Secondary,
                    WELCOME_SKIP,
                    Act::Skip,
                ))
                .children(flow.has_back().then(|| {
                    button(
                        "welcome-back",
                        "Back",
                        Variant::Secondary,
                        WELCOME_BACK,
                        Act::Back,
                    )
                }))
                .child(button(
                    "welcome-next",
                    next,
                    Variant::Primary,
                    WELCOME_NEXT,
                    Act::Next,
                )),
        )
}

pub(crate) fn screen(flow: WelcomeFlow, theme: &Theme, on_act: &OnAct) -> AnyElement {
    let (at, of) = flow.position();
    let head = div()
        .flex()
        .justify_between()
        .child(words(
            text::CAPTION,
            theme,
            Token::InkMuted,
            "Welcome to overbridge",
        ))
        .children((of > 1).then(|| {
            words(
                text::CAPTION,
                theme,
                Token::InkMuted,
                format!("{at} of {of}"),
            )
        }));

    div()
        .size_full()
        .flex()
        .justify_center()
        .child(
            div()
                .debug_selector(|| "welcome".to_owned())
                .flex()
                .flex_col()
                .size_full()
                .max_w(px(welcome::PAGE_MAX))
                .p(space_px(space::S32))
                .gap(space_px(space::S16))
                .child(head)
                .children(
                    flow.page()
                        .map(|page| words(text::TITLE, theme, Token::InkBright, page.title())),
                )
                .child(
                    div()
                        .id("welcome-page")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(flow.page().map(|page| features(page, theme))),
                )
                .child(footer(flow, theme, on_act)),
        )
        .into_any_element()
}
