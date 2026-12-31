//! Draws the Feedback panel; what it says is decided in `feedback_panel`.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::{
    FEEDBACK_PANEL_ACTIONED, FEEDBACK_PANEL_DISMISS, FEEDBACK_PANEL_HIDE, FEEDBACK_PANEL_ROW,
};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};
use ob_proto::gui::FeedbackState;

use crate::click_log::Press as _;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::feedback_panel::{Body, Decide, Panel, Row, shape};
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;

/// A press on a row, with the finding's id.
pub(crate) type OnRow = Rc<dyn Fn(&str, &mut Window, &mut App)>;
/// A press on a picked row's decision, with the finding's id.
pub(crate) type OnDecide = Rc<dyn Fn(&str, Decide, &mut Window, &mut App)>;

const fn ink(state: FeedbackState) -> Token {
    match state {
        FeedbackState::Fixed => Token::StatusDone,
        FeedbackState::Skipped => Token::InkMuted,
        FeedbackState::Open | FeedbackState::NeedsHuman | FeedbackState::Unknown => {
            Token::StatusAttention
        }
    }
}

fn offers(one: &Row, theme: &Theme, on_decide: &OnDecide) -> Div {
    let buttons = one.offers.iter().map(|&offer| {
        let id = one.id.clone();
        let on_decide = Rc::clone(on_decide);
        let name = format!("feedback-{}-{}", offer.outcome(), one.id);
        let selector = name.clone();
        let control = match offer {
            Decide::Actioned => FEEDBACK_PANEL_ACTIONED,
            Decide::Dismissed => FEEDBACK_PANEL_DISMISS,
        };

        div().debug_selector(move || selector).child(
            Button::new(gpui::SharedString::from(name), offer.label(), theme).on_press(
                control,
                move |_, window, cx| {
                    on_decide(&id, offer, window, cx);
                },
            ),
        )
    });

    div()
        .flex()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S12)))
        .pb(px(f32::from(space::S4)))
        .children(buttons)
}

fn row(one: &Row, theme: &Theme, on_row: &OnRow, on_decide: &OnDecide) -> AnyElement {
    let muted = paint(theme, Some(Token::InkMuted));
    let name = format!("feedback-row-{}", one.id);
    let selector = name.clone();
    let id = one.id.clone();
    let on_row = Rc::clone(on_row);
    let line = div()
        .id(gpui::SharedString::from(name))
        .debug_selector(move || selector)
        .flex()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S4)))
        .child(
            Icon::new(shape(one.state))
                .with_size(px(f32::from(size::PRIORITY_ICON)))
                .text_color(paint(theme, Some(ink(one.state)))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(paint(theme, Some(Token::InkBright)))
                .child(one.title.clone())
                .child(div().text_color(muted).child(one.place.clone()))
                .child(div().text_color(muted).child(one.advice.clone()))
                .child(div().text_color(muted).child(one.commits.clone()))
                .children((!one.decision.is_empty()).then(|| {
                    div()
                        .text_color(paint(theme, Some(Token::Ink)))
                        .child(one.decision.clone())
                }))
                .children(one.said.iter().map(|said| {
                    div()
                        .text_color(paint(theme, Some(Token::Ink)))
                        .child(said.clone())
                })),
        )
        .clickable(theme)
        .on_press(FEEDBACK_PANEL_ROW, move |_, window, cx| {
            on_row(&id, window, cx);
        });

    if one.picked {
        // beside the row, so a press on a button is no press on the row
        div()
            .flex_none()
            .bg(paint(theme, Some(Token::Selected)))
            .child(line)
            .child(offers(one, theme, on_decide))
            .into_any_element()
    } else {
        line.into_any_element()
    }
}

pub(crate) fn view(
    panel: &Panel,
    theme: &Theme,
    on_row: &OnRow,
    on_decide: &OnDecide,
    on_hide: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let muted = paint(theme, Some(Token::InkMuted));
    let header =
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .px(px(f32::from(space::S12)))
            .py(px(f32::from(space::S4)))
            .border_b_1()
            .border_color(paint(theme, Some(Token::Line)))
            .child(
                div()
                    .text_color(paint(theme, Some(Token::InkBright)))
                    .child("Feedback"),
            )
            .child(div().flex_1().text_color(muted).child(panel.head.clone()))
            .child(
                div()
                    .debug_selector(|| "feedback-panel-hide".to_owned())
                    .child(
                        IconButton::new("feedback-panel-hide", Lucide::Close, "Hide", theme)
                            .on_press(FEEDBACK_PANEL_HIDE, move |_, window, cx| {
                                on_hide(window, cx);
                            }),
                    ),
            );
    let content: Vec<AnyElement> = match &panel.body {
        Body::Said(words) => vec![said(words, theme).into_any_element()],
        Body::Listed(rows) => rows
            .iter()
            .map(|one| row(one, theme, on_row, on_decide))
            .collect(),
    };

    div()
        .debug_selector(|| "feedback-panel".to_owned())
        .size_full()
        .flex()
        .flex_col()
        .typeset(text::CAPTION)
        .child(header)
        .child(
            div()
                .id("feedback-panel-rows")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .py(px(f32::from(space::S4)))
                .children(content),
        )
        .into_any_element()
}

fn said(words: &'static str, theme: &Theme) -> Div {
    div()
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S8)))
        .text_color(paint(theme, Some(Token::InkMuted)))
        .child(words)
}
