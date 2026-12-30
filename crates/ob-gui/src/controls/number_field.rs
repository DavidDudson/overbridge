//! A whole number: typed, or stepped by one.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ElementId, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window,
    div, px,
};
use ob_gui_api::control_ids::ControlId;
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};

use super::bound_input::bound_input;
use super::icon_button::IconButton;
use super::paint;
use super::text_field::TextField;
use crate::lucide::Lucide;

/// The design's field, wide enough for a unit beside it.
const WIDTH: f32 = 112.0;

type OnType = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type OnStep = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct NumberField {
    id: SharedString,
    value: SharedString,
    unit: SharedString,
    theme: Theme,
    error: Option<SharedString>,
    disabled: bool,
    on_type: Option<OnType>,
    on_step: Option<([ControlId; 2], OnStep)>,
}

impl NumberField {
    /// `id` must differ between fields on screen, since the typed text is kept under it.
    pub(crate) fn new(
        id: impl Into<SharedString>,
        value: impl Into<SharedString>,
        theme: &Theme,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            unit: SharedString::default(),
            theme: theme.clone(),
            error: None,
            disabled: false,
            on_type: None,
            on_step: None,
        }
    }

    pub(crate) fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = unit.into();
        self
    }

    pub(crate) fn error(mut self, message: Option<String>) -> Self {
        self.error = message.map(Into::into);
        self
    }

    pub(crate) const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn on_type(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_type = Some(Rc::new(handler));
        self
    }

    /// The controls are down, then up.
    pub(crate) fn on_press(
        mut self,
        controls: [ControlId; 2],
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_step = Some((controls, Rc::new(handler)));
        self
    }
}

fn stepper(
    id: &SharedString,
    up: bool,
    theme: &Theme,
    on_step: Option<&([ControlId; 2], OnStep)>,
) -> IconButton {
    let (word, icon, name) = if up {
        ("up", Lucide::Plus, "Add one")
    } else {
        ("down", Lucide::Minus, "Take one away")
    };
    let button = IconButton::new(
        ElementId::from((ElementId::from(id.clone()), word)),
        icon,
        name,
        theme,
    );
    let Some(([down, more], handler)) = on_step else {
        return button;
    };
    let handler = Rc::clone(handler);

    button.on_press(if up { *more } else { *down }, move |_, window, cx| {
        handler(up, window, cx);
    })
}

impl RenderOnce for NumberField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let on_type = self.on_type;
        let input = bound_input(
            ElementId::from(self.id.clone()),
            self.value,
            move |typed, window, cx| {
                if let Some(on_type) = &on_type {
                    on_type(typed, window, cx);
                }
            },
            window,
            cx,
        );
        let field = TextField::new(&input, "", &self.theme)
            .bare()
            .code()
            .disabled(self.disabled);
        let field = match self.error {
            Some(error) => field.error(error),
            None => field,
        };
        let (id, theme, disabled) = (&self.id, &self.theme, self.disabled);
        let [down, up] = [false, true].map(|up| {
            stepper(id, up, theme, self.on_step.as_ref()).disabled(disabled)
        });

        div()
            .flex()
            .items_start()
            .gap(px(f32::from(space::S4)))
            .child(down)
            .child(div().w(px(WIDTH)).child(field))
            .child(up)
            .when(!self.unit.is_empty(), |row| {
                row.child(
                    div()
                        .h(px(f32::from(size::CONTROL)))
                        .flex()
                        .items_center()
                        .text_size(px(f32::from(text::CAPTION.size)))
                        .text_color(paint(&self.theme, Some(Token::InkMuted)))
                        .child(self.unit),
                )
            })
    }
}
