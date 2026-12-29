use std::rc::Rc;

use gpui::{
    AnyElement, App, FocusHandle, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    ParentElement as _, Styled as _, Window, div, px,
};
use ob_gui_api::control_ids::{AGENT_PICK_EFFORT, AGENT_PICK_MODEL, AGENT_PICKER_BACK};
use ob_gui_api::metrics::{radius, space};
use ob_gui_api::{Theme, Token};

use crate::agent_picker::{Field, KEPT, PENDING, Picker};
use crate::controls::button::{Button, Variant};
use crate::controls::paint;
use crate::controls::segmented_control::SegmentedControl;
use crate::lucide::Lucide;
use crate::overlays::surface;

const WIDTH: f32 = 352.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickerPress {
    Choose(Field, &'static str),
    GoBack,
    Close,
}

pub(crate) type OnPress = Rc<dyn Fn(PickerPress, &mut Window, &mut App)>;

pub(crate) fn panel(
    picker: &Picker,
    focus: &FocusHandle,
    theme: &Theme,
    on_press: &OnPress,
) -> AnyElement {
    let muted = paint(theme, Some(Token::InkMuted));
    let line = || {
        div()
            .border_t_1()
            .border_color(paint(theme, Some(Token::Line)))
    };
    let pad = |element: gpui::Div| {
        element
            .px(px(f32::from(space::S12)))
            .py(px(f32::from(space::S6)))
    };
    let models = picker.models.iter().enumerate().map(|(index, choice)| {
        let (on_press, value) = (Rc::clone(on_press), choice.value);
        let mut button = Button::new(("picker-model", index), choice.label, theme)
            .variant(if choice.chosen {
                Variant::Secondary
            } else {
                Variant::Ghost
            })
            .on_press(AGENT_PICK_MODEL, move |_, window, cx| {
                on_press(PickerPress::Choose(Field::Model, value), window, cx);
            });
        if choice.chosen {
            button = button.icon(Lucide::Check);
        }
        if index == 0 {
            button = button.focus_handle(focus);
        }

        div().flex().px(px(f32::from(space::S8))).child(button)
    });
    let chosen = picker
        .efforts
        .iter()
        .position(|choice| choice.chosen)
        .unwrap_or(usize::MAX);
    let values: Vec<&'static str> = picker.efforts.iter().map(|choice| choice.value).collect();
    let pick = Rc::clone(on_press);
    let efforts = SegmentedControl::new(
        "picker-effort",
        picker.efforts.iter().map(|choice| choice.label),
        chosen,
        theme,
    )
    .on_press(AGENT_PICK_EFFORT, move |index, window, cx| {
        if let Some(value) = values.get(index) {
            pick(PickerPress::Choose(Field::Effort, value), window, cx);
        }
    });
    let back = picker.back.clone().map(|label| {
        let on_press = Rc::clone(on_press);
        pad(div()).child(
            Button::new("picker-back", label, theme)
                .variant(Variant::Ghost)
                .on_press(AGENT_PICKER_BACK, move |_, window, cx| {
                    on_press(PickerPress::GoBack, window, cx);
                }),
        )
    });
    let (escape, outside) = (Rc::clone(on_press), Rc::clone(on_press));

    surface(div(), theme, radius::POPUP)
        .id("agent-picker")
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                escape(PickerPress::Close, window, cx);
            }
        })
        .on_mouse_down_out(move |_, window, cx| outside(PickerPress::Close, window, cx))
        .occlude()
        .w(px(WIDTH))
        .flex()
        .flex_col()
        .py(px(f32::from(space::S4)))
        .child(pad(div()).text_color(muted).child("Model"))
        .children(models)
        .child(line())
        .child(
            pad(div())
                .flex()
                .items_center()
                .child(div().flex_1().text_color(muted).child("Effort"))
                .child(efforts),
        )
        .child(line())
        .child(
            pad(div())
                .child(picker.from.clone())
                .child(div().text_color(muted).child(KEPT))
                .children(
                    picker
                        .pending
                        .then(|| div().text_color(muted).child(PENDING)),
                ),
        )
        .children(back)
        .into_any_element()
}
