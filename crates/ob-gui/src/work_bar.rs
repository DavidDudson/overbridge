use std::rc::Rc;

use gpui::{
    AnyElement, App, Entity, IntoElement, ParentElement as _, Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use ob_gui_api::Theme;
use ob_gui_api::metrics::{size, space};
use ob_gui_views::{Chip, ChipState, Grouping, WorklistScope};

use crate::controls::button::{Button, Variant};
use crate::controls::segmented_control::SegmentedControl;
use crate::controls::text_field::TextField;
use crate::lucide::Lucide;

const SCOPES: [WorklistScope; 3] = [
    WorklistScope::Assigned,
    WorklistScope::Unassigned,
    WorklistScope::All,
];

/// No option is on while the repos' configured scopes differ.
pub(crate) fn scope_switch(
    scope: Option<WorklistScope>,
    theme: &Theme,
    pick: impl Fn(WorklistScope, &mut Window, &mut App) + 'static,
) -> SegmentedControl {
    let on = SCOPES
        .iter()
        .position(|option| Some(*option) == scope)
        .unwrap_or(SCOPES.len());

    SegmentedControl::new("work-scope", ["Mine", "Unassigned", "All"], on, theme).on_select(
        move |index, window, cx| {
            if let Some(chosen) = SCOPES.get(index) {
                pick(*chosen, window, cx);
            }
        },
    )
}

const GROUPINGS: [(Grouping, &str); 3] = [
    (Grouping::Repo, "By repo"),
    (Grouping::Flat, "Next up"),
    (Grouping::Epic, "By epic"),
];

pub(crate) fn group_switch(
    grouping: Grouping,
    theme: &Theme,
    group: impl Fn(Grouping, &mut Window, &mut App) + 'static,
) -> SegmentedControl {
    let on = GROUPINGS
        .iter()
        .position(|(option, _)| *option == grouping)
        .unwrap_or(GROUPINGS.len());

    SegmentedControl::new("work-group", GROUPINGS.map(|(_, label)| label), on, theme).on_select(
        move |index, window, cx| {
            if let Some((chosen, _)) = GROUPINGS.get(index) {
                group(*chosen, window, cx);
            }
        },
    )
}

pub(crate) fn blocked_toggle(
    show: bool,
    theme: &Theme,
    pick: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new("work-show-blocked", "Show blocked", theme)
        .variant(if show {
            Variant::Primary
        } else {
            Variant::Secondary
        })
        .on_click(move |_, window, cx| pick(!show, window, cx))
}

pub(crate) fn view_switch(
    graph: bool,
    theme: &Theme,
    pick: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> SegmentedControl {
    SegmentedControl::new("work-view", ["List", "Graph"], usize::from(graph), theme)
        .on_select(move |index, window, cx| pick(index == 1, window, cx))
}

pub(crate) fn level_switch(
    epic_level: bool,
    theme: &Theme,
    pick: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> SegmentedControl {
    SegmentedControl::new(
        "work-level",
        ["Tasks", "Epics"],
        usize::from(epic_level),
        theme,
    )
    .on_select(move |index, window, cx| pick(index == 1, window, cx))
}

pub(crate) fn work_bar(
    chips: [ChipState; 8],
    filter: &Entity<InputState>,
    theme: &Theme,
    switches: Vec<AnyElement>,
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
        .on_click(move |_, window, cx| toggle(state.chip, window, cx))
    });

    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .p(px(f32::from(space::S6)))
        .children(switches)
        .children(buttons)
        .child(div().flex_1())
        .child(
            div()
                .w(px(f32::from(size::FILTER_FIELD)))
                .child(TextField::new(filter, "Filter tickets", theme).icon(Lucide::Search)),
        )
}
