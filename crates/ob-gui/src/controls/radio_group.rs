//! One of a few choices that each need a line saying what they do; short ones take a
//! [`super::segmented_control::SegmentedControl`].

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ElementId, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window,
    div, px,
};
use gpui_component::radio::Radio;
use ob_gui_api::control_ids::ControlId;
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Theme, Token};

use super::paint;
use crate::click_log;

type OnSelect = Rc<dyn Fn(usize, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct RadioGroup {
    id: SharedString,
    options: Vec<(SharedString, SharedString)>,
    selected: Option<usize>,
    theme: Theme,
    disabled: bool,
    on_select: Option<(ControlId, OnSelect)>,
}

impl RadioGroup {
    /// Each option is its label and what it does.
    pub(crate) fn new(
        id: impl Into<SharedString>,
        options: impl IntoIterator<Item = (&'static str, &'static str)>,
        selected: Option<usize>,
        theme: &Theme,
    ) -> Self {
        Self {
            id: id.into(),
            options: options
                .into_iter()
                .map(|(label, detail)| (label.into(), detail.into()))
                .collect(),
            selected,
            theme: theme.clone(),
            disabled: false,
            on_select: None,
        }
    }

    pub(crate) const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn on_press(
        mut self,
        control: ControlId,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some((control, Rc::new(handler)));
        self
    }
}

impl RenderOnce for RadioGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let colour = |token| paint(&self.theme, Some(token));
        let options = self
            .options
            .into_iter()
            .enumerate()
            .map(|(index, (label, detail))| {
                let radio = Radio::new(ElementId::from((
                    ElementId::from(self.id.clone()),
                    index.to_string(),
                )))
                .label(label)
                .checked(self.selected == Some(index))
                .disabled(self.disabled);
                let radio = match self.on_select.clone() {
                    Some((control, handler)) => radio.on_change(move |_, window, cx| {
                        click_log::record(control, window, cx);
                        handler(index, window, cx);
                    }),
                    None => radio,
                };
                div()
                    .flex()
                    .flex_col()
                    .child(radio)
                    .when(!detail.is_empty(), |option| {
                        option.child(
                            div()
                                .pl(px(f32::from(space::S24)))
                                .text_size(px(f32::from(text::CAPTION.size)))
                                .text_color(colour(Token::InkMuted))
                                .child(detail),
                        )
                    })
            });

        div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(f32::from(space::S8)))
            .children(options)
    }
}
