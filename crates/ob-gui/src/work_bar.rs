use std::rc::Rc;

use gpui::{App, Entity, IntoElement as _, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::input::InputState;
use ob_gui_api::Theme;
use ob_gui_api::control_ids::{
    ControlId, WORK_FILTER, WORK_GROUP_EPIC, WORK_GROUP_NEXT, WORK_GROUP_REPO, WORK_LEVEL_EPICS,
    WORK_LEVEL_TASKS, WORK_SCOPE_ALL, WORK_SCOPE_MINE, WORK_SCOPE_UNASSIGNED, WORK_SHOW_BLOCKED,
    WORK_VIEW_GRAPH, WORK_VIEW_HELD, WORK_VIEW_KANBAN,
    WORK_VIEW_LIST,
};
use ob_gui_api::metrics::size;
use ob_gui_views::{Chip, ChipState, Grouping, WorkView, WorklistScope};

use crate::controls::text_field::TextField;
use crate::controls::view_header::{Control, OnChoice, OnPress, ViewHeader};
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
) -> Control {
    let on = SCOPES
        .iter()
        .position(|option| Some(*option) == scope)
        .unwrap_or(SCOPES.len());
    let select: OnChoice = Rc::new(move |index, window, cx| {
        if let Some(chosen) = SCOPES.get(index) {
            pick(*chosen, window, cx);
        }
    });

    Control::choice(
        ("work-scope", &SCOPE_CONTROLS),
        &["Mine", "Unassigned", "All"],
        on,
        theme,
        &select,
    )
}

const SCOPE_CONTROLS: [ControlId; 3] = [WORK_SCOPE_MINE, WORK_SCOPE_UNASSIGNED, WORK_SCOPE_ALL];
const GROUP_CONTROLS: [ControlId; 3] = [WORK_GROUP_REPO, WORK_GROUP_NEXT, WORK_GROUP_EPIC];
const VIEW_CONTROLS: [ControlId; 4] = [
    WORK_VIEW_LIST,
    WORK_VIEW_GRAPH,
    WORK_VIEW_KANBAN,
    WORK_VIEW_HELD,
];
const VIEWS: [(WorkView, &str); 4] = [
    (WorkView::List, "List"),
    (WorkView::Graph, "Graph"),
    (WorkView::Kanban, "Kanban"),
    (WorkView::Held, "Held"),
];
const LEVEL_CONTROLS: [ControlId; 2] = [WORK_LEVEL_TASKS, WORK_LEVEL_EPICS];

const GROUPINGS: [(Grouping, &str); 3] = [
    (Grouping::Repo, "By repo"),
    (Grouping::Flat, "Next up"),
    (Grouping::Epic, "By epic"),
];

pub(crate) fn group_switch(
    grouping: Grouping,
    theme: &Theme,
    group: impl Fn(Grouping, &mut Window, &mut App) + 'static,
) -> Control {
    let on = GROUPINGS
        .iter()
        .position(|(option, _)| *option == grouping)
        .unwrap_or(GROUPINGS.len());
    let select: OnChoice = Rc::new(move |index, window, cx| {
        if let Some((chosen, _)) = GROUPINGS.get(index) {
            group(*chosen, window, cx);
        }
    });

    Control::choice(
        ("work-group", &GROUP_CONTROLS),
        &GROUPINGS.map(|(_, label)| label),
        on,
        theme,
        &select,
    )
}

pub(crate) fn blocked_toggle(
    show: bool,
    theme: &Theme,
    pick: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Control {
    let toggle: OnPress = Rc::new(move |window, cx| pick(!show, window, cx));

    Control::button(
        ("work-show-blocked", WORK_SHOW_BLOCKED),
        "Show blocked".to_owned(),
        Some(show),
        theme,
        &toggle,
    )
}

pub(crate) fn view_switch(
    view: WorkView,
    theme: &Theme,
    pick: impl Fn(WorkView, &mut Window, &mut App) + 'static,
) -> Control {
    let on = VIEWS
        .iter()
        .position(|(option, _)| *option == view)
        .unwrap_or(VIEWS.len());
    let select: OnChoice = Rc::new(move |index, window, cx| {
        if let Some((chosen, _)) = VIEWS.get(index) {
            pick(*chosen, window, cx);
        }
    });

    Control::choice(
        ("work-view", &VIEW_CONTROLS),
        &VIEWS.map(|(_, label)| label),
        on,
        theme,
        &select,
    )
}

pub(crate) fn level_switch(
    epic_level: bool,
    theme: &Theme,
    pick: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Control {
    let select: OnChoice = Rc::new(move |index, window, cx| pick(index == 1, window, cx));

    Control::choice(
        ("work-level", &LEVEL_CONTROLS),
        &["Tasks", "Epics"],
        usize::from(epic_level),
        theme,
        &select,
    )
}

/// The switches, then the chips when the view lists tickets; the filter field stays in the row at any width.
pub(crate) fn work_bar(
    chips: Option<[ChipState; 8]>,
    filter: &Entity<InputState>,
    theme: &Theme,
    switches: Vec<Control>,
    toggle: impl Fn(Chip, &mut Window, &mut App) + 'static,
) -> ViewHeader {
    let toggle = Rc::new(toggle);
    let buttons = chips.into_iter().flatten().map(|state| {
        let toggle = Rc::clone(&toggle);
        let press: OnPress = Rc::new(move |window, cx| toggle(state.chip, window, cx));
        Control::button(
            (state.chip.label(), WORK_FILTER),
            format!("{} {}", state.chip.label(), state.count),
            Some(state.on),
            theme,
            &press,
        )
    });
    let width = f32::from(size::FILTER_FIELD);
    let field = div()
        .w(px(width))
        .child(
            TextField::new(filter, "Filter tickets", theme)
                .icon(Lucide::Search)
                .bare(),
        )
        .into_any_element();

    ViewHeader {
        controls: switches.into_iter().chain(buttons).collect(),
        end: vec![(width, field)],
        ..ViewHeader::default()
    }
}
