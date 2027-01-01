//! Add each new control or library widget to [`WIDGETS`].

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Div, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::tag::Tag;
use gpui_component::{Icon, Sizable as _};
use ob_diff::parse_diff;
use ob_gui_api::control_ids::GALLERY;
use ob_gui_api::metrics::size;
use ob_gui_api::{
    Action, Activity, Card, ContextUse, Face, Key, Modifiers, Pane as _, Priority, Progress, Size,
    StateLook, Theme, Token,
};
use ob_gui_diff::{FindingSeverity, Findings, HeldMark};
use ob_gui_diff_gpui::DiffPane;
use ob_gui_fixture::{DIFF_PATCH, TERMINAL_OUTPUT};
use ob_gui_views::{CheckIcon, CheckKind};
use ob_proto::gui::{LocalCommit, LocalFile, LocalWork, RepoLocalWork, SafeWork};
use ob_terminal::{Screen, ScreenConfig, Snapshot};
use ob_terminal_gpui::{Palette, PaneKind, TerminalView};

use crate::agent_card::{Agent, AgentCard};
use crate::agent_status::{AgentState, AgentStatus};
use crate::check_icon;
use crate::context_gauge::ContextGauge;
use crate::controls::button::{Button, Variant};
use crate::controls::checkbox::Checkbox;
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::{Bell, IconButton};
use crate::controls::list_field::ListField;
use crate::controls::number_field::NumberField;
use crate::controls::paint;
use crate::controls::radio_group::RadioGroup;
use crate::controls::segmented_control::SegmentedControl;
use crate::controls::select::Select;
use crate::controls::switch::Switch;
use crate::controls::text_field::TextField;
use crate::controls::view_header::{Control, ViewHeader, segments_width};
use crate::daemon;
use crate::diffs;
use crate::fleet::{Project, Thread};
use crate::fleet_tree::FleetTree;
use crate::hatch::Hatch;
use crate::key_groups::Place;
use crate::lucide::Lucide;
use crate::needed::{Needed, Section, Spot};
use crate::needed_view;
use crate::overlays::command_palette::{CommandPalette, Entry as PaletteEntry, Group};
use crate::overlays::context_menu::{ContextMenu, Entry, Item, OpenMenu};
use crate::overlays::dialog::Dialog;
use crate::overlays::key_hint::KeyHint;
use crate::overlays::shortcuts::Shortcuts;
use crate::overlays::tooltip::{self, Tooltip};
use crate::pane_frame::PaneFrame;
use crate::removal;
use crate::removal_view;
use crate::sidebar::{Badge, block_name};
use crate::state_plate::{PlateState, StatePlate};
use ob_gui_api::{LimitRisk, MainCi, MainState};

use crate::status_bar::{Limit, Server, StatusBar, StatusFacts};
use crate::tab_strip::{Leading, TabItem, TabStrip};
use crate::terminals;
use crate::thread::samples;
use crate::title_bar::TitleBar;
use crate::workbench::{Side, Workbench};
use crate::workspace_card::{self, CardLook, Marks};
use crate::workspace_list::{self, Head};
use ob_state::Group as SidebarGroup;

const PAD: f32 = 10.0;
const GAP: f32 = 8.0;
const NAME_WIDTH: f32 = 130.0;
const FIELD_WIDTH: f32 = 180.0;
const SPECIMEN_WIDTH: f32 = 240.0;
const PANE_HEIGHT: f32 = 90.0;
const CARD_WIDTH: f32 = 300.0;
const TREE_HEIGHT: f32 = 300.0;
const STRIP_WIDTH: f32 = 520.0;
const WINDOW_WIDTH: f32 = 800.0;
const FRAME_HEIGHT: f32 = 240.0;
const BANNER_HEIGHT: f32 = 44.0;
const CODE_WIDTH: u16 = 720;
const DIFF_HEIGHT: u16 = 240;
const TERMINAL_COLUMNS: usize = 80;
const TERMINAL_ROWS: usize = 10;
const TERMINAL_HEIGHT: f32 = 216.0;

type Widget = (&'static str, fn(&Theme) -> Vec<AnyElement>);

const WIDGETS: [Widget; 42] = [
    ("Button", buttons),
    ("Clickable", clickables),
    ("IconButton", icon_buttons),
    ("NeededPanel", needed_panel),
    ("Checkbox", checkboxes),
    ("Switch", switches),
    ("SegmentedControl", segmented_controls),
    ("ViewHeader", view_headers),
    ("TextField", text_fields),
    ("NumberField", number_fields),
    ("RadioGroup", radio_groups),
    ("ListField", list_fields),
    ("Select", selects),
    ("Tag", tags),
    ("Icon", icons),
    ("CheckIcon", check_icons),
    ("AgentStatus", statuses),
    ("PaneFrame", pane_frames),
    ("Hatch", hatches),
    ("ContextGauge", gauges),
    ("StatePlate", plates),
    ("BlockHead", block_heads),
    ("WorkspaceCard", workspace_cards),
    ("TabStrip", tab_strips),
    ("TitleBar", title_bars),
    ("Shortcuts", shortcut_sheets),
    ("StatusBar", status_bars),
    ("Workbench", workbenches),
    ("KeyHint", key_hints),
    ("Tooltip", tooltips),
    ("ContextMenu", context_menus),
    ("Dialog", dialogs),
    ("CommandPalette", command_palettes),
    ("Message", samples::messages),
    ("ToolCall", samples::tool_calls),
    ("PlanList", samples::plan_lists),
    ("ApprovalPrompt", samples::approval_prompts),
    ("Composer", samples::composers),
    ("DiffView", diff_views),
    ("TerminalPane", terminal_panes),
    ("AgentCard", agent_cards),
    ("FleetTree", fleet_trees),
];

fn buttons(theme: &Theme) -> Vec<AnyElement> {
    let variants = [
        (Variant::Primary, "Primary"),
        (Variant::Secondary, "Secondary"),
        (Variant::Ghost, "Ghost"),
        (Variant::Danger, "Danger"),
    ];
    variants
        .into_iter()
        .flat_map(|(variant, name)| {
            let button = move |state: &str| {
                let id = SharedString::from(format!("gallery-{name}-{state}"));
                let label = if state.is_empty() {
                    name.to_owned()
                } else {
                    format!("{name} {state}")
                };
                Button::new(id, label, theme).variant(variant)
            };
            [
                button("")
                    .on_press(GALLERY, |_, _, _| {})
                    .into_any_element(),
                button("focused").show_focus(true).into_any_element(),
                button("disabled").disabled(true).into_any_element(),
            ]
        })
        .chain([Button::new("gallery-leading", "With icon", theme)
            .icon(Lucide::Plus)
            .into_any_element()])
        .chain([Button::new("gallery-bar", "In a bar", theme)
            .in_bar()
            .into_any_element()])
        .chain(
            [(false, "", "bare"), (true, "PR opened", "bare-lit")].map(|(lit, label, id)| {
                Button::new(SharedString::from(format!("gallery-{id}")), label, theme)
                    .icon(Lucide::Milestone)
                    .variant(Variant::Bare { lit })
                    .into_any_element()
            }),
        )
        .collect()
}

/// Point at each: a clickable row fills with hull, a selected one keeps its fill.
fn clickables(theme: &Theme) -> Vec<AnyElement> {
    let row = |label: &'static str, selected: bool| {
        let fill = if selected {
            Token::Selected
        } else {
            Token::Deck
        };
        div()
            .id(label)
            .px(px(PAD))
            .bg(paint(theme, Some(fill)))
            .child(label)
            .clickable_unless(selected, theme)
            .into_any_element()
    };
    vec![row("Clickable row", false), row("Selected row", true)]
}

fn icon_buttons(theme: &Theme) -> Vec<AnyElement> {
    let button = |id: &'static str| IconButton::new(id, Lucide::Settings, "Settings", theme);
    vec![
        button("gallery-icon")
            .on_press(GALLERY, |_, _, _| {})
            .into_any_element(),
        button("gallery-icon-off").on(false).into_any_element(),
        button("gallery-icon-on").on(true).into_any_element(),
        button("gallery-icon-focused")
            .show_focus(true)
            .into_any_element(),
        button("gallery-icon-disabled")
            .disabled(true)
            .into_any_element(),
    ]
    .into_iter()
    .chain(
        [
            ("gallery-count-none", 0),
            ("gallery-count", 3),
            ("gallery-count-over", 100),
        ]
        .map(|(id, count)| button(id).count(count).into_any_element()),
    )
    .chain(
        [(Bell::Quiet, 0), (Bell::Lit, 3), (Bell::Flash, 4)].map(|(bell, count)| {
            IconButton::new(
                SharedString::from(format!("gallery-bell-{count}")),
                Lucide::Bell,
                "Needs you",
                theme,
            )
            .count(count)
            .bell(bell)
            .into_any_element()
        }),
    )
    .collect()
}

fn checkboxes(theme: &Theme) -> Vec<AnyElement> {
    let checkbox = |id: &'static str, label, checked| Checkbox::new(id, label, checked, theme);
    vec![
        checkbox("gallery-check-on", "On", true)
            .on_press(GALLERY, |_, _, _| {})
            .into_any_element(),
        checkbox("gallery-check-off", "Off", false).into_any_element(),
        checkbox("gallery-check-focused", "Focused", true)
            .show_focus(true)
            .into_any_element(),
        checkbox("gallery-check-disabled", "Disabled off", false)
            .disabled(true)
            .into_any_element(),
        checkbox("gallery-check-disabled-on", "Disabled on", true)
            .disabled(true)
            .into_any_element(),
    ]
}

fn switches(theme: &Theme) -> Vec<AnyElement> {
    let switch = |id: &'static str, label, checked| Switch::new(id, label, checked, theme);
    vec![
        switch("gallery-switch-on", "On", true)
            .on_press(GALLERY, |_, _, _| {})
            .into_any_element(),
        switch("gallery-switch-off", "Off", false).into_any_element(),
        switch("gallery-switch-focused", "Focused", true)
            .show_focus(true)
            .into_any_element(),
        switch("gallery-switch-disabled", "Disabled off", false)
            .disabled(true)
            .into_any_element(),
        switch("gallery-switch-disabled-on", "Disabled on", true)
            .disabled(true)
            .into_any_element(),
    ]
}

fn number_fields(theme: &Theme) -> Vec<AnyElement> {
    let field = |id: &'static str, value: &'static str| NumberField::new(id, value, theme);
    vec![
        field("gallery-number", "2")
            .unit("at once")
            .into_any_element(),
        field("gallery-number-empty", "").into_any_element(),
        field("gallery-number-error", "9")
            .error(Some("This can't be more than 8.".to_owned()))
            .into_any_element(),
        field("gallery-number-disabled", "4")
            .disabled(true)
            .into_any_element(),
    ]
}

fn radio_groups(theme: &Theme) -> Vec<AnyElement> {
    let group = |id: &'static str, selected| {
        let options = [("Ask", "Wait for an answer."), ("Never", "")];
        RadioGroup::new(id, options, selected, theme)
    };
    vec![
        group("gallery-radio", Some(0))
            .on_press(GALLERY, |_, _, _| {})
            .into_any_element(),
        group("gallery-radio-none", None).into_any_element(),
        group("gallery-radio-disabled", Some(1))
            .disabled(true)
            .into_any_element(),
    ]
}

fn list_fields(theme: &Theme) -> Vec<AnyElement> {
    let list = |id: &'static str, items: &[&str]| {
        ListField::new(
            id,
            items.iter().map(|item| (*item).to_owned()).collect(),
            theme,
        )
    };
    vec![
        list("gallery-list", &["lint", "typecheck"]).into_any_element(),
        list("gallery-list-empty", &[]).into_any_element(),
        list("gallery-list-disabled", &["lint"])
            .disabled(true)
            .into_any_element(),
    ]
}

/// Every control inline, then the narrowest header with them moved into its menu.
fn view_headers(theme: &Theme) -> Vec<AnyElement> {
    let header = |width: f32| {
        let labels = ["Branch", "Uncommitted"];
        let switch = SegmentedControl::new("gallery-header-scope", labels, 0, theme)
            .in_bar()
            .into_any_element();
        ViewHeader {
            controls: vec![Control {
                width: segments_width(&labels),
                inline: switch,
                entries: vec![Entry::Item(Item::new("Branch").checked(true))],
            }],
            hint: Some("2 files hidden".to_owned()),
            keep_hint: false,
            ..ViewHeader::default()
        }
        .draw(theme, width, |_| {
            IconButton::new("gallery-header-more", Lucide::Ellipsis, "More", theme)
                .into_any_element()
        })
        .w(px(width))
        .into_any_element()
    };
    vec![header(480.0), header(f32::from(size::SPLIT_DIFF_MIN) / 2.0)]
}

fn segmented_controls(theme: &Theme) -> Vec<AnyElement> {
    vec![
        SegmentedControl::icons(
            "gallery-segments-icons",
            [
                (Lucide::Rows2, "Unified"),
                (Lucide::Columns2, "Side by side"),
                (Lucide::WholeWord, "Word diff"),
            ],
            0,
            theme,
        )
        .in_bar()
        .into_any_element(),
        SegmentedControl::new("gallery-segments", ["Unified", "Side by side"], 0, theme)
            .on_press(&[GALLERY; 2], |_, _, _| {})
            .into_any_element(),
        SegmentedControl::new(
            "gallery-segments-focused",
            ["Day", "Week", "Month", "Year"],
            1,
            theme,
        )
        .show_focus(true)
        .into_any_element(),
        SegmentedControl::new(
            "gallery-segments-bar",
            ["Unified", "Side by side"],
            0,
            theme,
        )
        .in_bar()
        .into_any_element(),
    ]
}

#[derive(IntoElement)]
struct FieldSample {
    id: &'static str,
    theme: Theme,
}

impl RenderOnce for FieldSample {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let state = window.use_keyed_state(id, cx, |window, cx| {
            let input = InputState::new(window, cx).placeholder("Search branches");
            match id {
                "gallery-field-empty" => input,
                _ => input.default_value("feat/gallery"),
            }
        });
        let field = match id {
            "gallery-field-empty" => {
                TextField::new(&state, "Empty", &self.theme).icon(Lucide::Search)
            }
            "gallery-field-bare" => TextField::new(&state, "Bare", &self.theme)
                .bare()
                .icon(Lucide::Search),
            "gallery-field-focused" => {
                TextField::new(&state, "Focused", &self.theme).show_focus(true)
            }
            "gallery-field-error" => TextField::new(&state, "Error", &self.theme)
                .code()
                .error("A branch with this name exists"),
            _ => TextField::new(&state, "Disabled", &self.theme).disabled(true),
        };
        div().w(px(FIELD_WIDTH)).child(field)
    }
}

#[derive(IntoElement)]
struct SelectSample {
    id: &'static str,
    theme: Theme,
}

impl RenderOnce for SelectSample {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let options: Vec<SharedString> = match id {
            "gallery-select-long" => (1..=12)
                .map(|number| format!("Workspace {number}").into())
                .collect(),
            _ => ["Haiku", "Sonnet", "Opus"].map(SharedString::from).to_vec(),
        };
        let state = window
            .use_keyed_state(id, cx, |window, cx| {
                Select::state(GALLERY, &options, 0, window, cx)
            })
            .read(cx)
            .clone();
        let select = |label| Select::new(&state, &options, label, &self.theme);
        let select = match id {
            "gallery-select-short" => select("Model"),
            "gallery-select-long" => select("With filter"),
            "gallery-select-focused" => select("Focused").show_focus(true),
            _ => select("Disabled").disabled(true),
        };
        div().w(px(FIELD_WIDTH)).child(select)
    }
}

fn text_fields(theme: &Theme) -> Vec<AnyElement> {
    [
        "gallery-field-empty",
        "gallery-field-bare",
        "gallery-field-focused",
        "gallery-field-error",
        "gallery-field-disabled",
    ]
    .map(|id| {
        let theme = theme.clone();
        FieldSample { id, theme }.into_any_element()
    })
    .into()
}

fn selects(theme: &Theme) -> Vec<AnyElement> {
    [
        "gallery-select-short",
        "gallery-select-long",
        "gallery-select-focused",
        "gallery-select-disabled",
    ]
    .map(|id| {
        let theme = theme.clone();
        SelectSample { id, theme }.into_any_element()
    })
    .into()
}

fn tags(_: &Theme) -> Vec<AnyElement> {
    [
        (Tag::primary(), "Primary"),
        (Tag::success(), "Success"),
        (Tag::warning(), "Warning"),
        (Tag::danger(), "Danger"),
    ]
    .into_iter()
    .map(|(tag, label)| tag.child(label).into_any_element())
    .collect()
}

fn icons(_: &Theme) -> Vec<AnyElement> {
    Lucide::ALL
        .iter()
        .map(|icon| {
            Icon::new(*icon)
                .with_size(px(f32::from(size::ICON)))
                .into_any_element()
        })
        .collect()
}

/// Every kind at full scope, then each size, then each result.
fn check_icons(theme: &Theme) -> Vec<AnyElement> {
    let test = CheckIcon::of("cargo test", crate::providers::PROVIDERS.vocabulary());
    let kinds = check_icon::KINDS.into_iter().map(|kind| {
        let icon = if kind == CheckKind::Refused {
            CheckIcon::REFUSED
        } else {
            CheckIcon { kind, ..test }
        };
        (icon, size::CHECK_ICON, Token::Ink)
    });
    let sizes = [
        size::CHECK_ICON_LARGE,
        size::CHECK_ICON_SMALL,
        size::CHECK_ICON_SMALLEST,
    ]
    .into_iter()
    .map(|edge| (test, edge, Token::Ink));
    let results = [
        Token::InkMuted,
        Token::StatusRunning,
        Token::StatusDone,
        Token::StatusFailed,
    ]
    .into_iter()
    .map(|token| (test, size::CHECK_ICON, token));

    kinds
        .chain(sizes)
        .chain(results)
        .map(|(icon, edge, token)| check_icon::drawn(icon, edge, token, theme).into_any_element())
        .collect()
}

fn statuses(theme: &Theme) -> Vec<AnyElement> {
    AgentState::ALL
        .into_iter()
        .map(|state| AgentStatus::new(state, theme).into_any_element())
        .collect()
}

fn pane_frames(theme: &Theme) -> Vec<AnyElement> {
    [(true, "Has the keyboard"), (false, "Does not")]
        .into_iter()
        .map(|(keyboard, content)| {
            div()
                .w(px(SPECIMEN_WIDTH))
                .h(px(PANE_HEIGHT))
                .child(PaneFrame::new(theme, "Thread", content).keyboard(keyboard))
                .into_any_element()
        })
        .collect()
}

fn hatches(theme: &Theme) -> Vec<AnyElement> {
    vec![
        div()
            .w(px(SPECIMEN_WIDTH))
            .child(Hatch::new(theme))
            .into_any_element(),
    ]
}

fn gauges(theme: &Theme) -> Vec<AnyElement> {
    let pane = |used, label| ContextGauge::new(theme, used, 200_000, label).into_any_element();
    vec![
        pane(0, "0 / 200k"),
        pane(62_000, "62k / 200k"),
        pane(188_000, "188k / 200k, compacting soon"),
        pane(200_000, "200k / 200k"),
        ContextGauge::new(theme, 62_000, 200_000, "31%")
            .card()
            .into_any_element(),
    ]
}

fn block_heads(theme: &Theme) -> Vec<AnyElement> {
    let shown = |block, open, ringed, badges| {
        let head = Head {
            icon: None,
            ink: None,
            block,
            name: block_name(block),
            open,
            count: 2,
            ringed,
            badges,
        };

        div()
            .w(px(f32::from(size::SIDEBAR)))
            .child(workspace_list::ring(
                workspace_list::head(&head, theme),
                ringed,
                theme,
            ))
            .into_any_element()
    };
    let badges = || {
        vec![
            Badge {
                group: SidebarGroup::BurningTokens,
                look: StateLook::default(),
                names: vec!["ws1".to_owned(), "ws2".to_owned()],
            },
            Badge {
                group: SidebarGroup::WaitingOnOthers,
                look: StateLook::default(),
                names: vec!["ws3".to_owned()],
            },
        ]
    };

    vec![
        shown("Needs input", true, false, Vec::new()),
        shown("Working", false, false, badges()),
        shown("Idle", false, true, badges()),
    ]
}

fn plates(theme: &Theme) -> Vec<AnyElement> {
    PlateState::ALL
        .into_iter()
        .map(|state| StatePlate::new(theme, state).into_any_element())
        .collect()
}

/// One card per sidebar state, then one working card per other condition.
fn workspace_cards(theme: &Theme) -> Vec<AnyElement> {
    let cell = |stage: usize| match stage {
        0..=2 => "done",
        4 => "running",
        _ => "pending",
    };
    let sample = |group: SidebarGroup, errors, pct| Card {
        ws: format!("sample-{}", group.key()),
        activity: Activity::Busy,
        claims: Vec::new(),
        iceboxed: false,
        blocked: false,
        review: false,
        group: Some(group.key().to_owned()),
        waiting_since: None,
        face: Face {
            title: Some("Retry webhook deliveries with exponential backoff".to_owned()),
            item: Some("#4127".to_owned()),
            priority: Some(Priority {
                name: "high".to_owned(),
                icon: String::new(),
            }),
            context: Some(ContextUse {
                pct,
                compacted: false,
            }),
            detail: Some(group.label().to_owned()),
            ask: Some("Allow the lint, or merge the two branches?".to_owned()),
            progress: Some(Progress {
                cells: (0..16).map(|stage| cell(stage).to_owned()).collect(),
                current: "mob-review".to_owned(),
                mergeable: false,
                closed: false,
            }),
            errors,
            ..Face::default()
        },
        block: Some(group.label().to_owned()),
        tasks: None,
        since: None,
        background: false,
    };
    let shown = |name: String, card: Card, marks: Marks| {
        let id = format!("{name}-{}", card.ws);

        div()
            .w(px(f32::from(size::SIDEBAR)))
            .child(workspace_card::card(&id, CardLook::of(&card), marks, theme))
            .into_any_element()
    };
    let at_rest = Marks::default();
    let selected = Marks {
        selected: true,
        ..Marks::default()
    };
    let ringed = Marks {
        ringed: true,
        ..Marks::default()
    };
    let working = SidebarGroup::BurningTokens;

    SidebarGroup::ALL
        .into_iter()
        .map(|group| shown("state".to_owned(), sample(group, 0, 40), at_rest))
        .chain([
            shown("selected".to_owned(), sample(working, 0, 40), selected),
            shown("keyboard".to_owned(), sample(working, 0, 40), ringed),
            shown("context".to_owned(), sample(working, 0, 74), at_rest),
            shown("errors".to_owned(), sample(working, 1, 40), at_rest),
        ])
        .collect()
}

fn tab_strips(theme: &Theme) -> Vec<AnyElement> {
    let threads = || {
        vec![
            TabItem::new("Fix retry backoff")
                .leading(Leading::Status(AgentState::NeedsYou))
                .closable(),
            TabItem::new("Cache star charts")
                .leading(Leading::Status(AgentState::Running))
                .closable(),
            TabItem::new("planner.rs")
                .leading(Leading::Icon(Lucide::FileText))
                .closable(),
        ]
    };
    let screens = vec![TabItem::new("Fleet"), TabItem::new("Reviews").badge(4)];
    let strip = |width, strip: TabStrip| {
        div()
            .w(px(width))
            .h_full()
            .child(strip.on_press(GALLERY, |_, _, _| {}).on_close(|_, _, _| {}))
            .into_any_element()
    };
    vec![
        strip(
            STRIP_WIDTH,
            TabStrip::new("gallery-tabs-keyboard", threads(), 0, theme).keyboard(true),
        ),
        strip(
            STRIP_WIDTH,
            TabStrip::new("gallery-tabs-idle", threads(), 2, theme),
        ),
        strip(
            SPECIMEN_WIDTH,
            TabStrip::new("gallery-tabs-overflow", threads(), 2, theme),
        ),
        div()
            .h(px(f32::from(size::TITLE_BAR)))
            .child(strip(
                SPECIMEN_WIDTH,
                TabStrip::new("gallery-tabs-tall", screens, 0, theme).tall(),
            ))
            .into_any_element(),
    ]
}

fn shortcut_sheets(theme: &Theme) -> Vec<AnyElement> {
    vec![Shortcuts::card(theme, Place::List, None, Vec::new(), None).into_any_element()]
}

fn title_bars(theme: &Theme) -> Vec<AnyElement> {
    let screens = |reviews: Option<u32>| {
        let review = TabItem::new("Reviews");
        vec![
            TabItem::new("Fleet"),
            match reviews {
                Some(count) => review.badge(count),
                None => review,
            },
        ]
    };
    let window = |id: &'static str, bar: TitleBar| {
        div()
            .id(id)
            .w(px(WINDOW_WIDTH))
            .child(
                bar.on_screen(|_, _, _| {})
                    .on_settings(|_, _, _| {})
                    .on_help(|_, _, _| {})
                    // A specimen's close button must not close the real window.
                    .on_close_window(|_, _, _| {}),
            )
            .into_any_element()
    };
    vec![
        window("gallery-title-1", TitleBar::new(screens(None), 0, theme)),
        window("gallery-title-2", TitleBar::new(screens(Some(4)), 1, theme)),
        window(
            "gallery-title-3",
            TitleBar::new(screens(None), 0, theme).trailing(Button::new(
                "gallery-title-trailing",
                "Exit full view",
                theme,
            )),
        ),
    ]
}

fn status_bars(theme: &Theme) -> Vec<AnyElement> {
    let facts = |server, apps, percents: [u8; 2]| StatusFacts {
        server,
        heard: Rc::default(),
        components: None,
        build: daemon::own_build(),
        mains: [
            ("overbridge", MainState::Passing),
            ("nix-home", MainState::Failing),
            ("docs", MainState::Running),
        ]
        .map(|(repo, state)| MainCi {
            repo: repo.to_owned(),
            state,
            branch: None,
            head: None,
            url: None,
            at: None,
            checks: Vec::new(),
            unread: 0,
        })
        .into(),
        apps,
        errors: Vec::new(),
        unseen: false,
        limits: ["5h", "7d"]
            .into_iter()
            .zip(percents)
            .map(|(name, percent)| Limit {
                name: name.into(),
                percent,
                resets_at: 0,
                risk: Some(match percent {
                    0..50 => LimitRisk::Low,
                    50..90 => LimitRisk::Medium,
                    _ => LimitRisk::High,
                }),
                projected: None,
            })
            .collect(),
    };
    [
        facts(Server::Connected, Some(12), [62, 38]),
        facts(Server::Disconnected, Some(0), [0, 100]),
        facts(Server::Connecting, None, [0, 0]),
    ]
    .into_iter()
    .map(|facts| {
        div()
            .w(px(WINDOW_WIDTH))
            .child(StatusBar::new(facts, theme).on_open(|_, _, _| {}))
            .into_any_element()
    })
    .collect()
}

fn workbenches(theme: &Theme) -> Vec<AnyElement> {
    let frame = |id: &'static str, width: f32, side, banner: bool| {
        let pane = |name: &'static str| div().p(px(PAD)).child(name);
        let plates = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(GAP))
            .p(px(PAD))
            .children(
                PlateState::ALL
                    .into_iter()
                    .take(3)
                    .map(|state| StatePlate::new(theme, state)),
            );
        let mut bench = Workbench::new(theme)
            .at_width(width)
            .title(
                TitleBar::new(vec![TabItem::new("Fleet")], 0, theme)
                    // A specimen's close button must not close the real window.
                    .on_close_window(|_, _, _| {}),
            )
            .sidebar(size::SIDEBAR, pane("Sidebar"))
            .rail(plates)
            .thread(pane("Thread"))
            .work("Changes", size::DIFF_PANEL, pane("Changes"))
            .status(StatusBar::new(
                StatusFacts {
                    server: if banner {
                        Server::Disconnected
                    } else {
                        Server::Connected
                    },
                    heard: Rc::default(),
                    components: None,
                    build: daemon::own_build(),
                    mains: Vec::new(),
                    apps: None,
                    errors: Vec::new(),
                    unseen: false,
                    limits: Vec::new(),
                },
                theme,
            ))
            .side(side)
            .keyboard(side == Side::Work)
            .on_side(|_, _, _| {});
        if banner {
            bench = bench.banner(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(BANNER_HEIGHT))
                    .px(px(PAD))
                    .child("Server disconnected"),
            );
        }
        div()
            .id(id)
            .w(px(width))
            .h(px(FRAME_HEIGHT))
            .child(bench)
            .into_any_element()
    };
    vec![
        frame("gallery-bench-wide", 1200.0, Side::Thread, false),
        frame("gallery-bench-tab", 1000.0, Side::Work, false),
        frame("gallery-bench-rail", 700.0, Side::Thread, false),
        frame("gallery-bench-banner", 1200.0, Side::Thread, true),
    ]
}

fn key_hints(theme: &Theme) -> Vec<AnyElement> {
    ["e", "shift-x", "ctrl-space y", "F6", " ", "escape"]
        .into_iter()
        .map(|key| KeyHint::new(key, theme).into_any_element())
        .chain([KeyHint::action(Action::Enter, theme).into_any_element()])
        .collect()
}

fn tooltips(theme: &Theme) -> Vec<AnyElement> {
    let button = |id: &'static str| IconButton::new(id, Lucide::Plus, "New thread", theme);
    vec![
        tooltip::tip("Running for 4 minutes", theme).into_any_element(),
        Tooltip::new(
            "gallery-tooltip-hover",
            "New thread",
            div().child("Hover me"),
            theme,
        )
        .into_any_element(),
        Tooltip::new(
            "gallery-tooltip-focus",
            "New thread",
            button("gallery-tooltip-button").untipped().show_focus(true),
            theme,
        )
        .show_focus(true)
        .into_any_element(),
        div()
            .w(px(NAME_WIDTH))
            .child(Tooltip::new(
                "gallery-tooltip-cut",
                "Rebase the branch onto main and rerun the checks",
                div()
                    .truncate()
                    .child("Rebase the branch onto main and rerun the checks"),
                theme,
            ))
            .into_any_element(),
    ]
}

fn menu_entries() -> Vec<Entry> {
    vec![
        Entry::Header("#4119 Waiting".into()),
        Entry::Item(Item::new("Open in editor").on_press(GALLERY, |_, _| {})),
        Entry::Item(Item::new("Open PR")),
        Entry::Item(Item::new("Follow edits").checked(true)),
        Entry::Item(Item::new("Show threads").checked(false)),
        Entry::Separator,
        Entry::Item(Item::new("Thaw").disabled("not iceboxed")),
        Entry::Separator,
        Entry::Item(Item::new("Remove workspace…").destructive()),
    ]
}

fn context_menus(theme: &Theme) -> Vec<AnyElement> {
    vec![
        OpenMenu::new("gallery-menu", menu_entries(), theme).into_any_element(),
        ContextMenu::new(
            "gallery-context",
            div().child("Right-click me"),
            menu_entries(),
            theme,
        )
        .into_any_element(),
    ]
}

#[derive(IntoElement)]
struct DialogSample {
    id: &'static str,
    dialog: Dialog,
    theme: Theme,
}

impl RenderOnce for DialogSample {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let card = self.dialog.card(&self.theme, window);
        let Self { id, dialog, theme } = self;
        let opener =
            Button::new(id, "Open dialog", &theme).on_press(GALLERY, move |_, window, cx| {
                dialog.clone().open(&theme, window, cx);
            });
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(GAP))
            .child(card)
            .child(opener)
    }
}

fn dialogs(theme: &Theme) -> Vec<AnyElement> {
    let discard = Dialog::new(
        "Discard this worktree?",
        "This deletes the folder and the branch. It has 42 added lines that aren't merged anywhere else.",
        "Discard worktree",
    )
    .cancel("Keep it")
    .destructive();
    let merge = Dialog::new(
        "Merge into main?",
        "The branch is merged and the workspace stays open.",
        "Merge",
    )
    .other("Open PR", GALLERY, |_, _| {})
    .body(|| div().child("2 commits, 9 files").into_any_element())
    .width(580)
    .on_press(GALLERY, |_, _| {});
    let work = LocalWork {
        ws: "w1".to_owned(),
        digest: String::new(),
        repos: vec![RepoLocalWork {
            repo: "app".to_owned(),
            branch: None,
            commits: vec![LocalCommit {
                sha: "7c1e9ab".to_owned(),
                subject: String::new(),
            }],
            uncommitted: vec![LocalFile {
                path: "src/prefs.rs".to_owned(),
                added: Some(41),
                removed: Some(12),
            }],
            untracked: vec![LocalFile {
                path: "notes/backfill.md".to_owned(),
                added: None,
                removed: None,
            }],
            safe: SafeWork {
                commits: Some(9),
                pr: Some(214),
                review_comments: Some(14),
            },
            blocked: None,
        }],
    };
    let remove = removal_view::dialog(
        &removal::removal("#4119", Some("Drop the legacy currency table"), &work),
        theme,
    )
    .other("Remove and lose these", GALLERY, |_, _| {});
    [
        ("gallery-dialog-discard", discard),
        ("gallery-dialog-merge", merge),
        ("gallery-dialog-remove", remove),
    ]
    .map(|(id, dialog)| {
        DialogSample {
            id,
            dialog,
            theme: theme.clone(),
        }
        .into_any_element()
    })
    .into()
}

fn needed_panel(theme: &Theme) -> Vec<AnyElement> {
    let item = |section, icon, title: &str, detail: &str| Needed {
        section,
        target: Spot::Orchestrator,
        icon,
        title: title.to_owned(),
        detail: detail.to_owned(),
    };
    let items = [
        item(
            Section::Agents,
            Lucide::CircleQuestionMark,
            "#4119",
            "Which database should the migration target?",
        ),
        item(Section::Agents, Lucide::CircleX, "#4088", "2 checks failed"),
        item(
            Section::Mergeable,
            Lucide::GitMerge,
            "app#4102",
            "Add idempotency keys",
        ),
        item(
            Section::Reviews,
            Lucide::GitPullRequest,
            "app#4127",
            "Upgrade tokio to 1.44",
        ),
    ];
    let ignore: needed_view::OnPress = Rc::new(|_, _, _| {});

    [&items[..], &[]]
        .into_iter()
        .map(|shown| needed_view::panel(shown, theme, &ignore).into_any_element())
        .collect()
}

fn palette_groups() -> Vec<Group> {
    let entry = |id: &str, label: &str, key: Option<&str>| {
        let mut entry = PaletteEntry::new(id.to_owned(), label.to_owned());
        entry.key = key.map(|key| key.to_owned().into());
        entry
    };
    let mut blocked = entry("merge-4127", "Merge #4127", None);
    blocked.reason = Some("CI is failing".into());
    let mut upgrade = entry("go-4087", "Upgrade tokio to 1.44, merged", None);
    upgrade.lead = Some("#4087".into());
    vec![
        Group {
            title: "Actions".into(),
            entries: vec![
                entry(
                    "merge-4102",
                    "Merge #4102 Add idempotency keys",
                    Some("ctrl-space m"),
                ),
                entry(
                    "conflict-4119",
                    "Resolve merge conflict in #4119",
                    Some("ctrl-space c"),
                ),
                blocked,
            ],
        },
        Group {
            title: "Go to".into(),
            entries: vec![upgrade],
        },
    ]
}

#[derive(IntoElement)]
struct PaletteSample {
    id: &'static str,
    query: &'static str,
    theme: Theme,
}

impl RenderOnce for PaletteSample {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let held = window.use_keyed_state(self.id, cx, |window, cx| {
            cx.new(|cx| {
                let recents = vec!["go-4087".into()];
                let palette =
                    CommandPalette::new(palette_groups(), recents, &self.theme, window, cx);
                palette.set_query(self.query, window, cx);
                palette
            })
        });
        let palette = held.read(cx).clone();
        palette.update(cx, |palette, _| palette.set_theme(self.theme.clone()));
        let target = palette.clone();
        let typed = self.query;
        let opener = Button::new((self.id, 1_usize), "Open palette", &self.theme).on_press(
            GALLERY,
            move |_, window, cx| {
                CommandPalette::open(&target, window, cx);
                target.update(cx, |palette, cx| palette.set_query(typed, window, cx));
            },
        );
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(GAP))
            .child(palette)
            .child(opener)
    }
}

fn command_palettes(theme: &Theme) -> Vec<AnyElement> {
    [
        ("gallery-palette-recent", ""),
        ("gallery-palette-match", "mer"),
        ("gallery-palette-none", "fix login"),
    ]
    .map(|(id, query)| {
        PaletteSample {
            id,
            query,
            theme: theme.clone(),
        }
        .into_any_element()
    })
    .into()
}

#[derive(IntoElement)]
struct DiffSample {
    id: &'static str,
    theme: Theme,
}

impl RenderOnce for DiffSample {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let theme = self.theme;
        let state = window.use_keyed_state(id, cx, |_, _| {
            let files = parse_diff(DIFF_PATCH).unwrap_or_default();
            let mut pane = DiffPane::new(files, theme.clone(), diffs::pane_config());
            pane.set_findings(sample_findings());
            pane.resized(Size {
                width: u32::from(CODE_WIDTH),
                height: u32::from(DIFF_HEIGHT),
            });
            if id == "gallery-diff-inline" {
                pane.key(&Key {
                    name: "m".to_owned(),
                    modifiers: Modifiers::NONE,
                });
            }
            pane
        });
        let view = state.update(cx, |pane, _| {
            pane.set_theme(theme);
            pane.view()
        });
        div()
            .w(px(f32::from(CODE_WIDTH)))
            .h(px(f32::from(DIFF_HEIGHT)))
            .child(view)
    }
}

/// One finding sent and one toggled off.
fn sample_findings() -> Findings {
    let held = |line, severity, keep, summary: &str| HeldMark {
        repo: String::new(),
        stale: false,
        file: "src/planner/retry.rs".to_owned(),
        line,
        severity,
        keep,
        summary: summary.to_owned(),
    };
    Findings::new(vec![
        held(
            20,
            FindingSeverity::ChangeRequested,
            true,
            "Retry-After is not capped",
        ),
        held(
            22,
            FindingSeverity::Nit,
            false,
            "Jitter could live in backoff",
        ),
    ])
}

fn sample_screen() -> Snapshot {
    let mut screen = Screen::new(TERMINAL_COLUMNS, TERMINAL_ROWS, ScreenConfig::default());
    screen.feed(TERMINAL_OUTPUT);
    screen.snapshot()
}

/// No session behind it.
#[derive(IntoElement)]
struct TerminalSample {
    theme: Theme,
}

impl RenderOnce for TerminalSample {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let config = terminals::pane_config(PaneKind::Shell, &self.theme).view;
        let state = window.use_keyed_state("gallery-terminal", cx, |_, cx| {
            let mut view = TerminalView::new(cx, config, |_| {});
            view.set_snapshot(sample_screen(), cx);
            view
        });
        let palette = Palette::from(&self.theme);
        state.update(cx, |view, _| view.set_palette(palette));
        div()
            .relative()
            .w(px(f32::from(CODE_WIDTH)))
            .h(px(TERMINAL_HEIGHT))
            .child(state)
            .child(div().absolute().inset_0().block_mouse_except_scroll())
    }
}

fn diff_views(theme: &Theme) -> Vec<AnyElement> {
    ["gallery-diff-split", "gallery-diff-inline"]
        .map(|id| {
            let theme = theme.clone();
            DiffSample { id, theme }.into_any_element()
        })
        .into()
}

fn terminal_panes(theme: &Theme) -> Vec<AnyElement> {
    let theme = theme.clone();
    vec![TerminalSample { theme }.into_any_element()]
}

fn agent_cards(theme: &Theme) -> Vec<AnyElement> {
    use AgentState::{Done, Failed, Idle, NeedsYou, Queued, Running};

    // state, title, summary, context used of 200k, seconds idle
    let samples: [(AgentState, &str, &str, u64, u64); 7] = [
        (
            NeedsYou,
            "Fix retry backoff",
            "Wants to run cargo test -p planner",
            118_000,
            5,
        ),
        (
            Running,
            "Cache star charts",
            "Editing src/charts/cache.rs",
            62_000,
            240,
        ),
        (
            Failed,
            "Upgrade sqlx to 0.8",
            "Build failed: 3 errors in db/pool.rs",
            176_000,
            1_860,
        ),
        (Done, "Rename Vec3 helpers", "Ready for review", 90_000, 720),
        (
            Idle,
            "Write migration notes",
            "Waiting for your next message",
            0,
            7_200,
        ),
        (
            Queued,
            "Paginate the docking log",
            "Waiting for a free slot",
            0,
            90_000,
        ),
        (
            Running,
            "A thread title far too long to fit on the one line a card gives it",
            "A summary that runs on past both of the lines a card keeps for it, so that the rest of it is cut off",
            20_000,
            0,
        ),
    ];
    samples
        .into_iter()
        .enumerate()
        .map(|(index, (state, title, summary, used, idle))| {
            let agent = Agent {
                state,
                title: title.into(),
                summary: summary.into(),
                project: "navcom".into(),
                name: "Claude Code".into(),
                context_used: used,
                context_total: 200_000,
                idle_secs: idle,
            };
            div()
                .w(px(CARD_WIDTH))
                .child(AgentCard::new(agent, theme).selected(index == 0))
                .into_any_element()
        })
        .collect()
}

fn sample_fleet() -> Vec<Project> {
    use AgentState::{Done, Failed, Idle, NeedsYou, Queued, Running};

    let thread = |id: &'static str, title: &'static str, state, idle_secs| Thread {
        id: id.into(),
        title: title.into(),
        state,
        idle_secs,
    };
    let project = |name: &'static str, threads| Project {
        id: name.into(),
        name: name.into(),
        threads,
    };
    vec![
        project(
            "navcom",
            vec![
                thread("retry", "Fix retry backoff", NeedsYou, Some(5)),
                thread("charts", "Cache star charts", Running, Some(240)),
                thread("vec3", "Rename Vec3 helpers", Done, Some(720)),
                thread("lint", "Lint the autopilot", Failed, Some(900)),
                thread("docs", "Draft the flight docs", Queued, None),
                thread("spike", "Spike a new router", Idle, Some(90_000)),
            ],
        ),
        project(
            "hangar-api",
            vec![thread("sqlx", "Upgrade sqlx to 0.8", NeedsYou, None)],
        ),
        project("dotfiles", Vec::new()),
    ]
}

#[derive(IntoElement)]
struct FleetSample {
    theme: Theme,
}

impl RenderOnce for FleetSample {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = self.theme;
        let fleet = window.use_keyed_state("gallery-fleet", cx, |_, cx| {
            let mut fleet = FleetTree::new(sample_fleet(), &theme, cx);
            fleet.select("retry", cx);
            fleet.fold("hangar-api", cx);
            fleet
        });
        fleet.update(cx, |fleet, _| fleet.theme = theme);
        div()
            .w(px(f32::from(size::SIDEBAR)))
            .h(px(TREE_HEIGHT))
            .child(fleet)
    }
}

fn fleet_trees(theme: &Theme) -> Vec<AnyElement> {
    vec![
        FleetSample {
            theme: theme.clone(),
        }
        .into_any_element(),
    ]
}

pub(crate) fn section(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .capture_any_mouse_down(|_, window, _| window.prevent_default())
        .gap(px(GAP))
        .p(px(PAD))
        .children(WIDGETS.iter().map(|(name, states)| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(GAP))
                .child(div().w(px(NAME_WIDTH)).child(*name))
                .children(states(theme))
        }))
}

#[cfg(test)]
mod tests {
    use ob_diff::LineKind;
    use ob_terminal::Paint;
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_code_fixtures_show_every_line_kind_and_both_test_colours() {
        let files = parse_diff(DIFF_PATCH).unwrap_or_default();
        let lines: Vec<LineKind> = files
            .iter()
            .flat_map(|file| &file.hunks)
            .flat_map(|hunk| &hunk.lines)
            .map(|line| line.kind)
            .collect();
        let shown = [LineKind::Context, LineKind::Added, LineKind::Removed]
            .map(|kind| lines.iter().filter(|line| **line == kind).count());
        let screen = sample_screen();
        let inked = |word: &str| {
            screen
                .lines
                .iter()
                .flatten()
                .find(|run| run.text.trim() == word)
                .map(|run| run.style.foreground)
        };

        assert_eq!(
            (shown, inked("ok"), inked("FAILED")),
            ([5, 3, 1], Some(Paint::Indexed(2)), Some(Paint::Indexed(1)))
        );
    }
}
