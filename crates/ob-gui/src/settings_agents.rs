//! The Agents page: a table of roles, each with its model, its effort and one reset. A search lists the same
//! settings as rows, which draw their drop-down from here.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Div, Entity, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div, px,
};
use gpui_component::IndexPath;
use gpui_component::select::{SearchableVec, SelectEvent};
use ob_gui_api::control_ids::{SETTINGS_RESET, SETTINGS_SELECT};
use ob_gui_api::metrics::{settings as sizes, space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{SettingChoice, SettingRow, SettingsPane};
use serde_json::Value;

use crate::controls::paint;
use crate::controls::select::{self, Select};
use crate::settings_view::{Act, OnAct, button, control, different, ink, origin, space_px};

/// What a pick in the drop-down writes; none resets the key.
type Picks = Vec<(SharedString, Option<Value>)>;

/// The entry for no value, the choices, and the held value when it is none of them.
fn picks(value: &Value, choices: &[SettingChoice], unset: &str) -> (Picks, usize) {
    let held = value.as_str();
    let other = held
        .filter(|held| choices.iter().all(|choice| choice.value != *held))
        .map(|held| (SharedString::from(held.to_owned()), Some(value.clone())));
    let picks: Picks = std::iter::once((SharedString::from(unset.to_owned()), None))
        .chain(choices.iter().map(|choice| {
            (
                SharedString::from(choice.label),
                Some(Value::from(choice.value)),
            )
        }))
        .chain(other)
        .collect();
    let selected = held.map_or(0, |held| {
        picks
            .iter()
            .position(|(_, value)| value.as_ref().and_then(Value::as_str) == Some(held))
            .unwrap_or_default()
    });

    (picks, selected)
}

/// What the drop-down's confirmed entry asks for.
fn act(
    key: &'static str,
    picks: &Picks,
    event: &SelectEvent<SearchableVec<SharedString>>,
) -> Option<Act> {
    let SelectEvent::Confirm(label) = event;
    let (_, value) = picks
        .iter()
        .find(|(held, _)| Some(held) == label.as_ref())?;

    Some(
        value
            .clone()
            .map_or(Act::Reset(key), |value| Act::Set(key, value)),
    )
}

/// What a drop-down is built from.
struct Listed {
    key: &'static str,
    options: Vec<SharedString>,
    selected: usize,
    picks: Picks,
    on_act: OnAct,
}

/// A drop-down that asks for what is picked in it.
fn selector(
    listed: Listed,
    window: &mut Window,
    cx: &mut Context<'_, Entity<select::State>>,
) -> Entity<select::State> {
    let Listed {
        key,
        options,
        selected,
        picks,
        on_act,
    } = listed;
    let state = Select::state(SETTINGS_SELECT, &options, selected, window, cx);
    cx.subscribe_in(&state, window, move |_, _, event, window, cx| {
        if let Some(act) = act(key, &picks, event) {
            on_act(act, window, cx);
        }
    })
    .detach();

    state
}

#[derive(IntoElement)]
struct Choice {
    key: &'static str,
    title: &'static str,
    picks: Picks,
    selected: usize,
    theme: Theme,
    disabled: bool,
    on_act: OnAct,
}

impl RenderOnce for Choice {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let options: Vec<SharedString> =
            self.picks.iter().map(|(label, _)| label.clone()).collect();
        // only new choices make a new select: one replaced on a pick would drop the keyboard it holds
        let id = SharedString::from(format!("settings-{}-{}", self.key, options.join("\u{1f}")));
        let listed = Listed {
            key: self.key,
            options: options.clone(),
            selected: self.selected,
            picks: self.picks,
            on_act: self.on_act,
        };
        let state = window.use_keyed_state(id, cx, |window, cx| selector(listed, window, cx));
        let state = state.read(cx).clone();
        let held = options.get(self.selected);
        if state.read(cx).selected_value() != held {
            let row = IndexPath::default().row(self.selected);
            state.update(cx, |state, cx| {
                state.set_selected_index(Some(row), window, cx);
            });
        }

        Select::new(&state, &options, self.title, &self.theme)
            .short()
            .disabled(self.disabled)
    }
}

pub(crate) fn choice(
    row: &SettingRow,
    choices: &'static [SettingChoice],
    repo: Option<&str>,
    theme: &Theme,
    on_act: &OnAct,
) -> AnyElement {
    let unset = if repo.is_some() { "Global" } else { "Default" };
    let (picks, selected) = picks(&row.value, choices, unset);

    Choice {
        key: row.setting.key,
        title: row.setting.title,
        picks,
        selected,
        theme: theme.clone(),
        disabled: row.origin.locked(),
        on_act: Rc::clone(on_act),
    }
    .into_any_element()
}

/// The role a row is one of, and its name.
fn role(row: &SettingRow) -> (&'static str, &'static str) {
    let setting = row.setting;

    (
        setting
            .key
            .rsplit_once('.')
            .map_or(setting.key, |(role, _)| role),
        setting
            .title
            .rsplit_once(' ')
            .map_or(setting.title, |(name, _)| name),
    )
}

fn column() -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(space_px(space::S4))
}

fn head(theme: &Theme) -> Div {
    let said = |label: &'static str| ink(theme, text::CAPTION, Token::InkMuted).child(label);

    div()
        .flex()
        .gap(space_px(space::S12))
        .pt(space_px(space::S16))
        .child(div().w(px(sizes::ROLE)).flex_none().child(said("Agent")))
        .child(column().child(said("Model")))
        .child(column().child(said("Effort")))
}

fn line(pane: &SettingsPane, cells: &[SettingRow], theme: &Theme, on_act: &OnAct) -> Div {
    let Some(first) = cells.first() else {
        return div();
    };
    let (key, name) = role(first);
    let resets: Vec<&'static str> = cells
        .iter()
        .filter(|cell| cell.can_reset)
        .map(|cell| cell.setting.key)
        .collect();
    let cell = |row: &SettingRow| {
        column()
            .child(control(pane, row, theme, on_act))
            .child(origin(row, pane.scope(), theme, on_act).flex_wrap())
            .children(different(row, theme, on_act))
    };
    let replaced = cells.iter().any(|cell| cell.replaces.is_some());

    div()
        .flex()
        .gap(space_px(space::S12))
        .py(space_px(space::S12))
        .border_b_1()
        .border_color(paint(theme, Some(Token::Line)))
        .when(replaced, |line| {
            line.pl(space_px(space::S12))
                .border_l_2()
                .border_color(paint(theme, Some(Token::Focus)))
        })
        .child(
            div()
                .w(px(sizes::ROLE))
                .flex_none()
                .flex()
                .flex_col()
                .items_start()
                .gap(space_px(space::S4))
                .child(ink(theme, text::LABEL_STRONG, Token::InkBright).child(name))
                .child(ink(theme, text::CAPTION, Token::InkMuted).child(first.setting.detail))
                .when(!resets.is_empty(), |column| {
                    column.child(button(
                        SharedString::from(format!("settings-reset-{key}")),
                        "Reset",
                        theme,
                        (SETTINGS_RESET, Act::ResetRole(resets)),
                        on_act,
                    ))
                }),
        )
        .children(cells.iter().map(cell))
}

/// One line for each role among `rows`, which hold a role's model and effort side by side.
pub(crate) fn table(
    pane: &SettingsPane,
    rows: &[SettingRow],
    theme: &Theme,
    on_act: &OnAct,
) -> Div {
    div()
        .flex()
        .flex_col()
        .when(!rows.is_empty(), |table| table.child(head(theme)))
        .children(
            rows.chunk_by(|one, next| role(one).0 == role(next).0)
                .map(|cells| line(pane, cells, theme, on_act)),
        )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    const CHOICES: &[SettingChoice] = &[SettingChoice {
        value: "low",
        label: "Low",
        detail: "",
    }];

    #[test]
    fn the_held_value_is_the_one_shown() {
        let cases: [(Value, &[&str], usize); 3] = [
            (json!(null), &["Default", "Low"], 0),
            (json!("low"), &["Default", "Low"], 1),
            (json!("mine"), &["Default", "Low", "mine"], 2),
        ];

        for (value, labels, selected) in cases {
            let (picks, at) = picks(&value, CHOICES, "Default");
            let shown: Vec<&str> = picks.iter().map(|(label, _)| label.as_ref()).collect();

            assert_eq!((shown.as_slice(), at), (labels, selected));
        }
    }
}
