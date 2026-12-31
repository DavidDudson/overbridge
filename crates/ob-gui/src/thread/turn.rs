//! A turn folded to two lines: what was asked, then how it went.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div, px,
};
use ob_gui_api::control_ids::TURN_FOLD;
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Theme, Token};

use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::fonts::Typeset as _;

type OnPress = Box<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct TurnLines {
    id: ElementId,
    asked: SharedString,
    said: SharedString,
    failed: SharedString,
    counts: SharedString,
    theme: Theme,
    on_press: OnPress,
}

impl TurnLines {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        (asked, said): (impl Into<SharedString>, impl Into<SharedString>),
        theme: &Theme,
        on_press: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            asked: asked.into(),
            said: said.into(),
            failed: SharedString::default(),
            counts: SharedString::default(),
            theme: theme.clone(),
            on_press: Box::new(on_press),
        }
    }

    /// The second line's end: the calls in ink, the failures in the failed colour.
    pub(crate) fn outcome(
        mut self,
        counts: impl Into<SharedString>,
        failed: impl Into<SharedString>,
    ) -> Self {
        self.counts = counts.into();
        self.failed = failed.into();
        self
    }
}

impl RenderOnce for TurnLines {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let ink = |token| paint(&self.theme, Some(token));
        let focus = ink(Token::Focus);
        let line = || div().min_w_0().truncate().typeset(text::LABEL);
        let end = |token, words: SharedString| {
            div()
                .flex_none()
                .typeset(text::READOUT)
                .text_color(ink(token))
                .child(words)
        };
        let press = self.on_press;
        let second = div()
            .flex()
            .gap(px(f32::from(space::S8)))
            .child(
                line()
                    .flex_1()
                    .text_color(ink(Token::InkMuted))
                    .child(self.said),
            )
            .when(!self.failed.is_empty(), |row| {
                row.child(end(Token::StatusFailed, self.failed.clone()))
            })
            .child(end(Token::InkMuted, self.counts));

        div()
            .id(self.id)
            .debug_selector(|| "turn-lines".to_owned())
            .flex()
            .flex_col()
            .px(px(f32::from(space::S12)))
            .py(px(f32::from(space::S2)))
            .border_1()
            .border_color(paint(&self.theme, None))
            .clickable(&self.theme)
            .tab_index(0)
            .focus_visible(move |style| style.border_color(focus))
            .on_press(TURN_FOLD, move |_, window, cx| press(window, cx))
            .child(line().text_color(ink(Token::InkBright)).child(self.asked))
            .child(second)
    }
}
