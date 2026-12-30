//! The card states table of the Settings screen: each state's plate, its label and its colour.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use ob_gui_api::control_ids::{SETTINGS_STATE_RESET, SETTINGS_SWATCH};
use ob_gui_api::metrics::{radius, settings as sizes, size, space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{SettingsPane, StateOverride, StatePart};
use ob_state::Group;

use crate::click_log::Press as _;
use crate::controls::bound_input::hinted_input;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::controls::text_field::TextField;
use crate::fonts::Typeset as _;
use crate::settings_view::{Act, OnAct};
use crate::state_plate::{PlateState, StatePlate};
use crate::top_view::color_token;

/// The names `state.rows` takes.
const COLORS: [&str; 7] = ["red", "yellow", "purple", "blue", "cyan", "grey", "green"];

/// One line per registry row a sidebar group draws; the groups that share one share the line.
fn states() -> impl Iterator<Item = (Group, &'static str)> {
    Group::ALL
        .into_iter()
        .filter(|group| !matches!(group, Group::LocalReview | Group::Iceboxed))
        .map(|group| {
            let name = if group == Group::Paused {
                "Paused, local review, iceboxed"
            } else {
                group.label()
            };

            (group, name)
        })
}

/// The colours one row offers.
struct Swatches<'a> {
    row: &'static str,
    default: &'a str,
    shown: &'a str,
    locked: bool,
}

fn swatch(of: &Swatches<'_>, name: &'static str, theme: &Theme, on_act: &OnAct) -> AnyElement {
    let (row, on) = (of.row, name == of.shown);
    let next = (name != of.default).then_some(name);
    let on_act = Rc::clone(on_act);
    let face = div()
        .id(SharedString::from(format!("settings-swatch-{row}-{name}")))
        .flex_none()
        .size(px(f32::from(size::BADGE)))
        .rounded(px(f32::from(radius::CONTROL)))
        .border_2()
        .border_color(paint(
            theme,
            Some(if on { Token::InkBright } else { Token::Deck }),
        ))
        .bg(paint(theme, Some(color_token(Some(name)))));
    if of.locked {
        return face.into_any_element();
    }

    face.clickable_unless(on, theme)
        .on_press(SETTINGS_SWATCH, move |_, window, cx| {
            on_act(Act::State(row, StatePart::Color, next), window, cx);
        })
        .into_any_element()
}

#[derive(IntoElement)]
struct LabelField {
    row: &'static str,
    value: SharedString,
    hint: SharedString,
    theme: Theme,
    locked: bool,
    on_act: OnAct,
}

impl gpui::RenderOnce for LabelField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (row, on_act) = (self.row, self.on_act);
        let input = hinted_input(
            SharedString::from(format!("settings-state-{row}")),
            (self.value, self.hint),
            move |typed, window, cx| {
                on_act(Act::Label(row, typed.to_owned()), window, cx);
            },
            window,
            cx,
        );

        div().w(px(sizes::NAV)).child(
            TextField::new(&input, "", &self.theme)
                .bare()
                .disabled(self.locked),
        )
    }
}

fn line(
    (group, name): (Group, &'static str),
    set: &StateOverride,
    locked: bool,
    theme: &Theme,
    on_act: &OnAct,
) -> Div {
    let row = group.look();
    let (label, _) = group.compiled();
    let changed = *set != StateOverride::default();
    // the colour the window draws unset, which is not always the registry row's
    let ink_drawn = PlateState::of(group).ink();
    let drawn = if ink_drawn == Token::StageMergeable {
        Token::StatusDone
    } else {
        ink_drawn
    };
    let color = COLORS
        .into_iter()
        .find(|name| color_token(Some(name)) == drawn)
        .unwrap_or_default();
    let shown = set.color.as_deref().unwrap_or(color);
    let ink = set.color.as_deref().map(|name| color_token(Some(name)));
    let reset = Rc::clone(on_act);
    let swatches = Swatches {
        row,
        default: color,
        shown,
        locked,
    };

    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .child(StatePlate::new(theme, PlateState::of(group)).recolored(theme, ink))
        .child(
            div()
                .w(px(sizes::NAV))
                .typeset(text::LABEL)
                .text_color(paint(theme, Some(Token::Ink)))
                .child(name),
        )
        .child(LabelField {
            row,
            value: set.label.clone().unwrap_or_default().into(),
            hint: label.into(),
            theme: theme.clone(),
            locked,
            on_act: Rc::clone(on_act),
        })
        .child(
            div().flex().gap(px(f32::from(space::S4))).children(
                COLORS
                    .into_iter()
                    .map(|name| swatch(&swatches, name, theme, on_act)),
            ),
        )
        .when(changed && !locked, |line| {
            line.child(
                Button::new(
                    SharedString::from(format!("settings-state-reset-{row}")),
                    "Reset",
                    theme,
                )
                .on_press(SETTINGS_STATE_RESET, move |_, window, cx| {
                    reset(Act::ResetState(row), window, cx);
                }),
            )
        })
}

pub(crate) fn table(
    pane: &SettingsPane,
    locked: bool,
    theme: &Theme,
    on_act: &OnAct,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S12)))
        .children(states().map(|state| {
            let set = pane.state_override(state.0.look());

            line(state, &set, locked, theme, on_act)
        }))
        .into_any_element()
}
