//! Draws the Settings screen: the pages on the left, the open page, the file the values make, and the save bar.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::{
    ControlId, SETTINGS_DISCARD, SETTINGS_DOWN, SETTINGS_LIST_ADD, SETTINGS_LIST_REMOVE,
    SETTINGS_MANUAL, SETTINGS_OPEN_CONFIG, SETTINGS_OPEN_LINE, SETTINGS_PAGE, SETTINGS_RADIO,
    SETTINGS_RESET, SETTINGS_RESET_ALL, SETTINGS_RESET_PAGE, SETTINGS_SAVE, SETTINGS_SCOPE,
    SETTINGS_SEGMENT, SETTINGS_TOGGLE, SETTINGS_UP,
};
use ob_gui_api::metrics::{TextStyle, radius, settings as sizes, space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{
    AGENTS_PAGE, Control, DocLine, HookCommand, OTHER_PAGE, Origin, REPOS_PAGE, SETTINGS_GROUPS,
    ScopeChoice, SettingChoice, SettingRow, SettingsPane, StatePart, patterns_of, plain,
    with_patterns,
};
use serde_json::Value;

use crate::click_log::Press as _;
use crate::controls::bound_input::bound_input;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::list_field::ListField;
use crate::controls::number_field::NumberField;
use crate::controls::paint;
use crate::controls::radio_group::RadioGroup;
use crate::controls::segmented_control::SegmentedControl;
use crate::controls::switch::Switch;
use crate::controls::text_field::TextField;
use crate::fonts::Typeset as _;
use crate::lines_view;
use crate::lucide::Lucide;
use crate::match_text::marked;
use crate::{settings_agents, settings_buttons, settings_mods, settings_states};

#[path = "settings_repos_view.rs"]
mod repos;

/// What a press or a keystroke on the screen asks for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Act {
    Page(&'static str),
    /// The "Settings for" switcher and the "Different in" links; none is every repo.
    Scope(Option<String>),
    Set(&'static str, Value),
    Type(&'static str, String),
    Step(&'static str, bool),
    Reset(&'static str),
    /// A card state's row typed into its label field.
    Label(&'static str, String),
    /// A part of a card state's row; None is the default.
    State(&'static str, StatePart, Option<&'static str>),
    ResetState(&'static str),
    /// A row of the Agents table: its model and its effort.
    ResetRole(Vec<&'static str>),
    ToggleButton(String),
    /// A mod switched on or off.
    ToggleMod(String),
    /// A button moved left (true) or right.
    MoveButton(String, bool),
    ResetPage,
    Manual,
    ResetAll,
    Discard,
    Save,
    /// A repo row's Drop or Keep.
    Repo(String),
    ToggleAdd,
    AddName(String),
    AddUrl(String),
    AddRepo,
    /// `config.yml`, at the line when a row asked.
    Open(Option<u32>),
}

pub(crate) type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App)>;

/// What the screen keeps between draws.
pub(crate) struct Held<'a> {
    pub(crate) page: &'a ScrollHandle,
    pub(crate) file: &'a ScrollHandle,
    pub(crate) find: &'a Entity<InputState>,
}

pub(crate) fn ink(theme: &Theme, style: TextStyle, token: Token) -> Div {
    div().typeset(style).text_color(paint(theme, Some(token)))
}

pub(crate) fn space_px(steps: u16) -> gpui::Pixels {
    px(f32::from(steps))
}

pub(crate) fn button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
    (control, act): (ControlId, Act),
    on_act: &OnAct,
) -> Button {
    let on_act = Rc::clone(on_act);

    Button::new(id, label, theme).on_press(control, move |_, window, cx| {
        on_act(act.clone(), window, cx);
    })
}

fn nav_item(
    id: SharedString,
    label: SharedString,
    (on, changed): (bool, usize),
    theme: &Theme,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .justify_between()
        .items_center()
        .gap(space_px(space::S8))
        .px(space_px(space::S12))
        .py(space_px(space::S4))
        .rounded(space_px(radius::CONTROL))
        .when(on, |item| item.bg(paint(theme, Some(Token::Selected))))
        .child(
            ink(
                theme,
                text::LABEL,
                if on { Token::InkBright } else { Token::Ink },
            )
            .min_w_0()
            .truncate()
            .child(label),
        )
        .when(changed > 0, |item| {
            item.child(
                ink(theme, text::CAPTION, Token::InkMuted)
                    .flex_none()
                    .child(format!("{changed} changed")),
            )
        })
}

fn heading(label: &'static str, theme: &Theme) -> Div {
    ink(theme, text::CAPTION, Token::InkMuted)
        .px(space_px(space::S12))
        .py(space_px(space::S8))
        .child(label)
}

fn scope_item(at: usize, choice: ScopeChoice, theme: &Theme, on_act: &OnAct) -> impl IntoElement {
    let label = choice
        .repo
        .as_deref()
        .map_or_else(|| "All repos (global)".to_owned(), plain);
    let on_act = Rc::clone(on_act);
    let repo = choice.repo;

    nav_item(
        SharedString::from(format!("settings-scope-{at}")),
        label.into(),
        (choice.open, choice.changes),
        theme,
    )
    .clickable(theme)
    .on_press(SETTINGS_SCOPE, move |_, window, cx| {
        on_act(Act::Scope(repo.clone()), window, cx);
    })
}

/// The switcher is left out while no repo is known.
fn switcher(pane: &SettingsPane, theme: &Theme, on_act: &OnAct) -> Option<Div> {
    let scopes = pane.scopes();

    (scopes.len() > 1).then(|| {
        div()
            .flex()
            .flex_col()
            .child(heading("Settings for", theme))
            .children(
                scopes
                    .into_iter()
                    .enumerate()
                    .map(|(at, choice)| scope_item(at, choice, theme, on_act)),
            )
    })
}

fn nav(
    pane: &SettingsPane,
    find: &Entity<InputState>,
    theme: &Theme,
    on_act: &OnAct,
) -> impl IntoElement {
    // the rows of a search are no one page's
    let open = (!pane.searching()).then(|| pane.page().id);
    let listed = pane.pages();
    let groups = SETTINGS_GROUPS
        .iter()
        .enumerate()
        .filter(|(group, _)| listed.iter().any(|page| page.group == *group))
        .map(|(group, name)| {
            let pages = listed
                .iter()
                .filter(|page| page.group == group)
                .map(|page| {
                    let on_act = Rc::clone(on_act);
                    let id = page.id;

                    nav_item(
                        SharedString::from(format!("settings-page-{id}")),
                        page.title.into(),
                        (open == Some(id), pane.unsaved_on(page)),
                        theme,
                    )
                    .clickable(theme)
                    .on_press(SETTINGS_PAGE, move |_, window, cx| {
                        on_act(Act::Page(id), window, cx);
                    })
                });

            div()
                .flex()
                .flex_col()
                .child(heading(name, theme))
                .children(pages)
        });

    div()
        .w(px(sizes::NAV))
        .flex_none()
        .min_h_0()
        .flex()
        .flex_col()
        .border_r_1()
        .border_color(paint(theme, Some(Token::Line)))
        .child(
            div()
                .p(space_px(space::S8))
                .child(TextField::new(find, "", theme).icon(Lucide::Search).bare()),
        )
        .child(
            div()
                .id("settings-nav")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(space_px(space::S8))
                .children(switcher(pane, theme, on_act))
                .children(groups),
        )
}

pub(crate) fn control(
    pane: &SettingsPane,
    row: &SettingRow,
    theme: &Theme,
    on_act: &OnAct,
) -> AnyElement {
    let key = row.setting.key;
    let locked = row.origin.locked();
    let id = SharedString::from(format!("settings-{key}"));

    match row.setting.control {
        Control::Number { unit, .. } => {
            let (typed, stepped) = (Rc::clone(on_act), Rc::clone(on_act));

            NumberField::new(id, row.text(), theme)
                .unit(unit)
                .error(row.error.clone())
                .disabled(locked)
                .on_type(move |text, window, cx| {
                    typed(Act::Type(key, text.to_owned()), window, cx);
                })
                .on_press([SETTINGS_DOWN, SETTINGS_UP], move |up, window, cx| {
                    stepped(Act::Step(key, up), window, cx);
                })
                .into_any_element()
        }
        Control::Toggle | Control::Hook { .. } => {
            let on_act = Rc::clone(on_act);

            let label = match (&row.hook, row.on()) {
                (None, _) => row.setting.title,
                (Some(_), true) => "On",
                (Some(_), false) => "Off",
            };

            let name = match row.hook {
                Some(_) => format!("{}: {label}", row.setting.title),
                None => label.to_owned(),
            };

            Switch::new(id, label, row.on(), theme)
                .accessible_name(name)
                .disabled(locked)
                .on_press(SETTINGS_TOGGLE, move |&next, window, cx| {
                    on_act(Act::Set(key, Value::from(next)), window, cx);
                })
                .into_any_element()
        }
        Control::ByRole => by_role(id, row, theme, on_act),
        Control::Segmented(choices) => segmented(id, row, choices, theme, on_act),
        Control::Choice(choices) => {
            settings_agents::choice(row, choices, pane.scope(), theme, on_act)
        }
        Control::Radio(choices) => radio(id, row, choices, theme, on_act),
        Control::Text => TextControl {
            key,
            value: row.text().into(),
            theme: theme.clone(),
            disabled: locked || row.mapping(),
            on_act: Rc::clone(on_act),
        }
        .into_any_element(),
        Control::List => list(id, row, theme, on_act),
        Control::Patterns { reason } => patterns(id, row, reason, theme, on_act),
        Control::States => settings_states::table(pane, locked, theme, on_act),
        Control::Buttons => settings_buttons::table(pane, locked, theme, on_act),
        Control::Mods => settings_mods::table(pane, locked, theme, on_act),
    }
}

fn picked(row: &SettingRow, choices: &[SettingChoice]) -> Option<usize> {
    choices.iter().position(|choice| row.picks(choice.value))
}

fn choose(
    key: &'static str,
    choices: &'static [SettingChoice],
    on_act: &OnAct,
) -> impl Fn(usize, &mut Window, &mut App) + 'static {
    let on_act = Rc::clone(on_act);

    move |index, window, cx| {
        if let Some(choice) = choices.get(index) {
            on_act(Act::Set(key, Value::from(choice.value)), window, cx);
        }
    }
}

fn segmented(
    id: SharedString,
    row: &SettingRow,
    choices: &'static [SettingChoice],
    theme: &Theme,
    on_act: &OnAct,
) -> AnyElement {
    let segments = SegmentedControl::new(
        id,
        choices.iter().map(|choice| choice.label),
        picked(row, choices).unwrap_or(choices.len()),
        theme,
    );
    if row.origin.locked() {
        return segments.into_any_element();
    }
    // picking a mapping's own editor again would drop its link
    let kept = row.mapping().then(|| picked(row, choices)).flatten();
    let pick = choose(row.setting.key, choices, on_act);

    segments
        .on_press(
            &vec![SETTINGS_SEGMENT; choices.len()],
            move |index, window: &mut Window, cx: &mut App| {
                if Some(index) != kept {
                    pick(index, window, cx);
                }
            },
        )
        .into_any_element()
}

fn by_role(id: SharedString, row: &SettingRow, theme: &Theme, on_act: &OnAct) -> AnyElement {
    let held = match row.value.as_bool() {
        Some(true) => 0,
        Some(false) => 1,
        None => 2,
    };
    let segments = SegmentedControl::new(id, ["On", "Off"], held, theme);
    if row.origin.locked() {
        return segments.into_any_element();
    }
    let (key, on_act) = (row.setting.key, Rc::clone(on_act));

    segments
        .on_press(
            &[SETTINGS_SEGMENT; 2],
            move |index, window: &mut Window, cx: &mut App| {
                on_act(Act::Set(key, Value::from(index == 0)), window, cx);
            },
        )
        .into_any_element()
}

fn radio(
    id: SharedString,
    row: &SettingRow,
    choices: &'static [SettingChoice],
    theme: &Theme,
    on_act: &OnAct,
) -> AnyElement {
    RadioGroup::new(
        id,
        choices.iter().map(|choice| (choice.label, choice.detail)),
        picked(row, choices),
        theme,
    )
    .disabled(row.origin.locked())
    .on_press(SETTINGS_RADIO, choose(row.setting.key, choices, on_act))
    .into_any_element()
}

fn list(id: SharedString, row: &SettingRow, theme: &Theme, on_act: &OnAct) -> AnyElement {
    let (key, on_act) = (row.setting.key, Rc::clone(on_act));
    let items = row
        .value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(ToOwned::to_owned)
        .collect();

    ListField::new(id, items, theme)
        .disabled(row.origin.locked())
        .on_press(
            [SETTINGS_LIST_ADD, SETTINGS_LIST_REMOVE],
            move |items, window, cx| {
                on_act(Act::Set(key, Value::from(items)), window, cx);
            },
        )
        .into_any_element()
}

fn patterns(
    id: SharedString,
    row: &SettingRow,
    reason: &'static str,
    theme: &Theme,
    on_act: &OnAct,
) -> AnyElement {
    let (key, on_act) = (row.setting.key, Rc::clone(on_act));
    let held = row.value.clone();

    ListField::new(id, patterns_of(&row.value), theme)
        .disabled(row.origin.locked())
        .on_press(
            [SETTINGS_LIST_ADD, SETTINGS_LIST_REMOVE],
            move |items, window, cx| {
                on_act(
                    Act::Set(key, with_patterns(&held, &items, reason)),
                    window,
                    cx,
                );
            },
        )
        .into_any_element()
}

#[derive(IntoElement)]
struct TextControl {
    key: &'static str,
    value: SharedString,
    theme: Theme,
    disabled: bool,
    on_act: OnAct,
}

impl gpui::RenderOnce for TextControl {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (key, on_act) = (self.key, self.on_act);
        let input = bound_input(
            SharedString::from(format!("settings-{key}")),
            self.value,
            move |typed, window, cx| on_act(Act::Type(key, typed.to_owned()), window, cx),
            window,
            cx,
        );

        div().w(px(sizes::NAV)).child(
            TextField::new(&input, "", &self.theme)
                .bare()
                .disabled(self.disabled),
        )
    }
}

fn source(row: &SettingRow, repo: Option<&str>, theme: &Theme, on_act: &OnAct) -> Div {
    let key = row.setting.key;
    let reset = if repo.is_some() {
        "Reset to global"
    } else {
        "Reset to default"
    };

    origin(row, repo, theme, on_act).when(row.can_reset, |line| {
        line.child(button(
            SharedString::from(format!("settings-reset-{key}")),
            reset,
            theme,
            (SETTINGS_RESET, Act::Reset(key)),
            on_act,
        ))
    })
}

/// Where a row's value comes from.
pub(crate) fn origin(row: &SettingRow, repo: Option<&str>, theme: &Theme, on_act: &OnAct) -> Div {
    let key = row.setting.key;
    let line = div().flex().items_center().gap(space_px(space::S8));
    let said = |text: SharedString| ink(theme, text::CAPTION, Token::InkMuted).child(text);
    let listed = row.setting.control != Control::Buttons;
    let global = || match row.replaces.as_deref().filter(|_| listed) {
        None | Some("") => "Set for this repo".into(),
        Some(value) => format!("Global is {value}").into(),
    };

    match row.origin {
        Origin::Config(at) => line
            .child(
                Icon::new(Lucide::Lock)
                    .xsmall()
                    .text_color(paint(theme, Some(Token::InkMuted))),
            )
            .child(said(format!("Set by config, line {at}").into()))
            .child(button(
                SharedString::from(format!("settings-line-{key}")),
                "Open",
                theme,
                (SETTINGS_OPEN_LINE, Act::Open(Some(at))),
                on_act,
            )),
        Origin::Env => line.child(said("Set by the environment".into())),
        Origin::Default | Origin::App | Origin::Global | Origin::Owner if row.changed => {
            line.child(said("Not saved".into()))
        }
        Origin::App if repo.is_some() => line.child(said(global())),
        Origin::App => line.child(said("Set here".into())),
        Origin::Global => line.child(said("Same as global".into())),
        Origin::Owner => line.child(said("Set for its owner in config.yml".into())),
        Origin::Default => line.child(said("Default".into())),
    }
}

/// The commands a hook's switch turns off, read-only.
fn hook(key: &'static str, command: &HookCommand, theme: &Theme, on_act: &OnAct) -> Div {
    let said = |text: String| ink(theme, text::CAPTION, Token::InkMuted).child(text);
    let lines = command
        .lines
        .iter()
        .map(|line| ink(theme, text::READOUT, Token::Ink).child(line.clone()));
    let none = command
        .lines
        .is_empty()
        .then(|| said("No command for every repo.".to_owned()));
    let own = command.repos.iter().flat_map(|(name, lines)| {
        let none = lines.is_empty().then_some(" runs nothing");
        let heading = said(format!("Own command in {name}{}", none.unwrap_or(":")));

        std::iter::once(heading).chain(
            lines
                .iter()
                .map(|line| ink(theme, text::READOUT, Token::Ink).child(line.clone())),
        )
    });
    let switched = [("On", &command.on_in), ("Off", &command.off_in)]
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(state, names)| said(format!("{state} in: {}", names.join(", "))));
    let from = command.line.map(|at| {
        div()
            .flex()
            .items_center()
            .gap(space_px(space::S8))
            .child(said(format!("Command set by config, line {at}")))
            .child(button(
                SharedString::from(format!("settings-command-{key}")),
                "Open",
                theme,
                (SETTINGS_OPEN_LINE, Act::Open(Some(at))),
                on_act,
            ))
    });

    div()
        .flex()
        .flex_col()
        .gap(space_px(space::S4))
        .children(lines)
        .children(none)
        .children(from)
        .children(own)
        .children(switched)
}

/// The repos that override a row, each a way into that repo.
pub(crate) fn different(row: &SettingRow, theme: &Theme, on_act: &OnAct) -> Option<Div> {
    let key = row.setting.key;

    (!row.differs.is_empty()).then(|| {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space_px(space::S8))
            .child(ink(theme, text::CAPTION, Token::InkMuted).child("Different in"))
            .children(row.differs.iter().enumerate().map(|(at, other)| {
                button(
                    SharedString::from(format!("settings-differs-{key}-{at}")),
                    if row.setting.control == Control::Buttons {
                        plain(&other.repo)
                    } else {
                        format!("{}: {}", plain(&other.repo), other.value)
                    },
                    theme,
                    (SETTINGS_SCOPE, Act::Scope(Some(other.repo.clone()))),
                    on_act,
                )
            }))
    })
}

fn setting(pane: &SettingsPane, row: &SettingRow, theme: &Theme, on_act: &OnAct) -> Div {
    let query = pane.query();
    let restart = row.restart.then_some("Takes effect after a restart.");
    let notes = row
        .note
        .clone()
        .into_iter()
        .chain(restart.map(String::from));

    div()
        .flex()
        .flex_col()
        .gap(space_px(space::S8))
        .py(space_px(space::S16))
        .border_b_1()
        .border_color(paint(theme, Some(Token::Line)))
        .when(row.replaces.is_some(), |setting| {
            setting
                .pl(space_px(space::S12))
                .border_l_2()
                .border_color(paint(theme, Some(Token::Focus)))
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap(space_px(space::S4))
                .child(
                    ink(theme, text::LABEL_STRONG, Token::InkBright)
                        .child(marked(row.setting.title, query)),
                )
                .child(
                    ink(theme, text::CAPTION, Token::InkMuted)
                        .child(marked(row.setting.key, query)),
                )
                .child(ink(theme, text::LABEL, Token::Ink).child(marked(row.setting.detail, query)))
                .children(notes.map(|note| ink(theme, text::CAPTION, Token::InkMuted).child(note))),
        )
        .children(
            row.hook
                .as_ref()
                .map(|command| hook(row.setting.key, command, theme, on_act)),
        )
        .child(div().flex().child(control(pane, row, theme, on_act)))
        .child(source(row, pane.scope(), theme, on_act).flex_wrap())
        .children(different(row, theme, on_act))
}

/// Where to go for what has no page.
fn elsewhere(theme: &Theme, on_act: &OnAct) -> Div {
    div()
        .flex()
        .gap(space_px(space::S8))
        .py(space_px(space::S16))
        .child(button(
            "settings-open-in-editor",
            "Open config.yml",
            theme,
            (SETTINGS_OPEN_CONFIG, Act::Open(None)),
            on_act,
        ))
        .child(button(
            "settings-manual",
            "Read the manual",
            theme,
            (SETTINGS_MANUAL, Act::Manual),
            on_act,
        ))
}

fn page(
    pane: &SettingsPane,
    scroll: &ScrollHandle,
    theme: &Theme,
    on_act: &OnAct,
) -> impl IntoElement {
    let shown = pane.page();
    let searching = pane.searching();
    let rows = pane.rows();
    let (title, detail) = if searching {
        (
            "Settings that match",
            SharedString::from(format!("{} found in every section", rows.len())),
        )
    } else {
        (shown.title, SharedString::from(shown.detail))
    };
    let listed = !searching && shown.id == REPOS_PAGE;
    let table = !searching && shown.id == AGENTS_PAGE;
    let other = !searching && shown.id == OTHER_PAGE;
    let empty = (rows.is_empty() && !listed && !other).then(|| {
        let said = if !pane.loaded() {
            "Reading the settings."
        } else if searching {
            "No setting matches that. Try a key, such as stall-seconds."
        } else if shown.settings.is_empty() {
            "This page is not built yet. Its settings are in config.yml."
        } else {
            "The server lists none of these settings."
        };
        ink(theme, text::LABEL, Token::InkMuted)
            .py(space_px(space::S16))
            .child(said)
    });
    let head = div()
        .flex()
        .justify_between()
        .items_center()
        .child(ink(theme, text::TITLE, Token::InkBright).child(title))
        .when(!searching && !rows.is_empty(), |head| {
            head.child(button(
                "settings-reset-page",
                "Reset page",
                theme,
                (SETTINGS_RESET_PAGE, Act::ResetPage),
                on_act,
            ))
        });

    div()
        .id("settings-page")
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .child(
            div()
                .max_w(px(sizes::PAGE_MAX))
                .px(space_px(space::S24))
                .py(space_px(space::S16))
                .child(head)
                .child(ink(theme, text::LABEL, Token::InkMuted).child(detail))
                .when(!shown.warning.is_empty(), |body| {
                    body.child(
                        ink(theme, text::LABEL, Token::StatusAttention)
                            .py(space_px(space::S8))
                            .child(shown.warning),
                    )
                })
                .children(empty)
                .children(listed.then(|| repos::body(pane, theme, on_act)))
                .children(other.then(|| elsewhere(theme, on_act)))
                .children(table.then(|| settings_agents::table(pane, &rows, theme, on_act)))
                .children(
                    rows.iter()
                        .filter(|_| !table)
                        .map(|row| setting(pane, row, theme, on_act)),
                ),
        )
}

fn file(
    lines: Vec<DocLine>,
    repo: Option<&str>,
    scroll: &ScrollHandle,
    theme: &Theme,
    on_act: &OnAct,
) -> impl IntoElement {
    let lines = lines.into_iter().map(|line| {
        let indent = "  ".repeat(line.depth);
        let from = line.line.map_or_default(|at| format!("  # line {at}"));

        ink(theme, text::READOUT, Token::Ink)
            .whitespace_nowrap()
            .child(format!("{indent}{}{from}", line.text))
    });

    div()
        .w(px(sizes::SIDE))
        .flex_none()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(space_px(space::S8))
        .p(space_px(space::S16))
        .border_l_1()
        .border_color(paint(theme, Some(Token::Line)))
        .child(ink(theme, text::HEADING, Token::InkBright).child("Values set"))
        .child(
            ink(theme, text::CAPTION, Token::InkMuted).child(repo.map_or_else(
                || "For every repo".to_owned(),
                |repo| format!("Only what differs in {}", plain(repo)),
            )),
        )
        .child(div().flex().child(button(
            "settings-open-config",
            "Open config.yml",
            theme,
            (SETTINGS_OPEN_CONFIG, Act::Open(None)),
            on_act,
        )))
        .child(
            div()
                .id("settings-file")
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .track_scroll(scroll)
                .children(lines),
        )
}

fn save_bar(pane: &SettingsPane, theme: &Theme, on_act: &OnAct) -> Div {
    let unsaved = pane.unsaved();
    let said = match unsaved {
        0 => "No changes".to_owned(),
        1 => "1 change not saved".to_owned(),
        count => format!("{count} changes not saved"),
    };

    div()
        .h(px(sizes::BAR))
        .flex_none()
        .flex()
        .items_center()
        .gap(space_px(space::S12))
        .px(space_px(space::S16))
        .border_t_1()
        .border_color(paint(theme, Some(Token::Line)))
        .child(ink(theme, text::LABEL, Token::Ink).child(said))
        .when(pane.has_errors(), |bar| {
            bar.child(ink(theme, text::LABEL, Token::StatusFailed).child(
                pane.error_elsewhere().map_or_else(
                    || "Fix the marked values to save.".to_owned(),
                    |repo| format!("Fix the marked values in {} to save.", plain(&repo)),
                ),
            ))
        })
        .child(div().flex_1())
        .child(button(
            "settings-reset-all",
            pane.scope().map_or_else(
                || "Reset all to default".to_owned(),
                |repo| format!("Reset {} to global", plain(repo)),
            ),
            theme,
            (SETTINGS_RESET_ALL, Act::ResetAll),
            on_act,
        ))
        .when(unsaved > 0, |bar| {
            bar.child(button(
                "settings-discard",
                "Discard",
                theme,
                (SETTINGS_DISCARD, Act::Discard),
                on_act,
            ))
        })
        .child(
            button(
                "settings-save",
                "Save",
                theme,
                (SETTINGS_SAVE, Act::Save),
                on_act,
            )
            .variant(Variant::Primary)
            .disabled(!pane.can_save()),
        )
}

/// The file view is left out of a window too narrow for it beside the page.
pub(crate) fn screen(
    pane: &SettingsPane,
    held: &Held<'_>,
    width: f32,
    theme: &Theme,
    on_act: &OnAct,
) -> Div {
    if let Some(error) = pane.failure() {
        lines_view::fault(error);
    }
    let beside = width >= sizes::NAV + sizes::PAGE_MIN + sizes::SIDE;

    div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(nav(pane, held.find, theme, on_act))
                .child(page(pane, held.page, theme, on_act))
                .when(beside, |body| {
                    body.child(file(
                        pane.document(),
                        pane.scope(),
                        held.file,
                        theme,
                        on_act,
                    ))
                }),
        )
        .child(save_bar(pane, theme, on_act))
}
