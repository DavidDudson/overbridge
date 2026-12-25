use std::rc::Rc;

use gpui::{App, Entity, IntoElement, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::input::InputState;
use ob_gui_api::Theme;
use ob_gui_api::metrics::{size, space};
use ob_gui_views::{Chip, ChipState};

use crate::controls::button::{Button, Variant};
use crate::controls::text_field::TextField;
use crate::lucide::Lucide;

pub(crate) fn work_bar(
    chips: [ChipState; 3],
    filter: &Entity<InputState>,
    theme: &Theme,
    toggle: impl Fn(Chip, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let toggle = Rc::new(toggle);
    let buttons = chips.map(|state| {
        let toggle = Rc::clone(&toggle);
        let variant = if state.on {
            Variant::Primary
        } else {
            Variant::Secondary
        };

        Button::new(
            state.chip.label(),
            format!("{} {}", state.chip.label(), state.count),
            theme,
        )
        .variant(variant)
        .hint(state.chip.key())
        .on_click(move |_, window, cx| toggle(state.chip, window, cx))
    });

    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .p(px(f32::from(space::S6)))
        .children(buttons)
        .child(div().flex_1())
        .child(
            div()
                .w(px(f32::from(size::FILTER_FIELD)))
                .child(TextField::new(filter, "Filter tickets", theme).icon(Lucide::Search)),
        )
}
