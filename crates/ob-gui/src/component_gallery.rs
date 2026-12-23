//! The component section of the gallery: each control and library widget as the theme draws it. A ticket that brings in
//! one adds it to [`WIDGETS`].

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::tag::Tag;
use gpui_component::{Icon, Sizable as _};
use ob_diff::parse_diff;
use ob_gui_api::metrics::size;
use ob_gui_api::{Key, Modifiers, Pane as _, Size, Theme};
use ob_gui_diff_gpui::DiffPane;
use ob_gui_fixture::{DIFF_PATCH, TERMINAL_OUTPUT};
use ob_terminal::{Screen, ScreenConfig, Snapshot};
use ob_terminal_gpui::{Palette, PaneKind, TerminalView};

use crate::agent_status::{AgentState, AgentStatus};
use crate::context_gauge::ContextGauge;
use crate::controls::button::{Button, Variant};
use crate::controls::checkbox::Checkbox;
use crate::controls::icon_button::IconButton;
use crate::controls::segmented_control::SegmentedControl;
use crate::controls::select::Select;
use crate::controls::switch::Switch;
use crate::controls::text_field::TextField;
use crate::diffs;
use crate::hatch::Hatch;
use crate::lucide::Lucide;
use crate::pane_frame::PaneFrame;
use crate::state_plate::{PlateState, StatePlate};
use crate::status_bar::{Limit, MainState, StatusBar, StatusFacts};
use crate::tab_strip::{Leading, TabItem, TabStrip};
use crate::terminals;
use crate::title_bar::TitleBar;
use crate::workbench::{Side, Workbench};

const PAD: f32 = 10.0;
const GAP: f32 = 8.0;
const NAME_WIDTH: f32 = 130.0;
const FIELD_WIDTH: f32 = 180.0;
const SPECIMEN_WIDTH: f32 = 240.0;
const PANE_HEIGHT: f32 = 90.0;
const STRIP_WIDTH: f32 = 520.0;
const WINDOW_WIDTH: f32 = 800.0;
const FRAME_HEIGHT: f32 = 240.0;
const BANNER_HEIGHT: f32 = 44.0;
const CODE_WIDTH: u16 = 720;
const DIFF_HEIGHT: u16 = 240;
const TERMINAL_COLUMNS: usize = 80;
const TERMINAL_ROWS: usize = 10;
const TERMINAL_HEIGHT: f32 = 216.0;

/// A row of the section: the widget's name and its states.
type Widget = (&'static str, fn(&Theme) -> Vec<AnyElement>);

const WIDGETS: [Widget; 20] = [
    ("Button", buttons),
    ("IconButton", icon_buttons),
    ("Checkbox", checkboxes),
    ("Switch", switches),
    ("SegmentedControl", segmented_controls),
    ("TextField", text_fields),
    ("Select", selects),
    ("Tag", tags),
    ("Icon", icons),
    ("AgentStatus", statuses),
    ("PaneFrame", pane_frames),
    ("Hatch", hatches),
    ("ContextGauge", gauges),
    ("StatePlate", plates),
    ("TabStrip", tab_strips),
    ("TitleBar", title_bars),
    ("StatusBar", status_bars),
    ("Workbench", workbenches),
    ("DiffView", diff_views),
    ("TerminalPane", terminal_panes),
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
                button("").on_click(|_, _, _| {}).into_any_element(),
                button("focused").show_focus(true).into_any_element(),
                button("disabled").disabled(true).into_any_element(),
            ]
        })
        .chain([Button::new("gallery-leading", "With icon", theme)
            .icon(Lucide::Plus)
            .into_any_element()])
        .collect()
}

fn icon_buttons(theme: &Theme) -> Vec<AnyElement> {
    let button = |id: &'static str| IconButton::new(id, Lucide::Settings, "Settings", theme);
    vec![
        button("gallery-icon")
            .on_click(|_, _, _| {})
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
}

fn checkboxes(theme: &Theme) -> Vec<AnyElement> {
    let checkbox = |id: &'static str, label, checked| Checkbox::new(id, label, checked, theme);
    vec![
        checkbox("gallery-check-on", "On", true)
            .on_change(|_, _, _| {})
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
            .on_change(|_, _, _| {})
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

fn segmented_controls(theme: &Theme) -> Vec<AnyElement> {
    vec![
        SegmentedControl::new("gallery-segments", ["Unified", "Side by side"], 0, theme)
            .on_select(|_, _, _| {})
            .into_any_element(),
        SegmentedControl::new(
            "gallery-segments-focused",
            ["Day", "Week", "Month", "Year"],
            1,
            theme,
        )
        .show_focus(true)
        .into_any_element(),
    ]
}

/// A sample text field, which keeps its own state for as long as the gallery draws it.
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

/// A sample select, which keeps its own state for as long as the gallery draws it.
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
            .use_keyed_state(id, cx, |window, cx| Select::state(&options, 0, window, cx))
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

fn plates(theme: &Theme) -> Vec<AnyElement> {
    PlateState::ALL
        .into_iter()
        .map(|state| StatePlate::new(theme, state).into_any_element())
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
    let screens = vec![
        TabItem::new("Fleet").hint("F2"),
        TabItem::new("Reviews").badge(4).hint("F3"),
    ];
    let strip = |width, strip: TabStrip| {
        div()
            .w(px(width))
            .child(strip.on_select(|_, _, _| {}).on_close(|_, _, _| {}))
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
        strip(
            SPECIMEN_WIDTH,
            TabStrip::new("gallery-tabs-tall", screens, 0, theme).tall(),
        ),
    ]
}

fn title_bars(theme: &Theme) -> Vec<AnyElement> {
    let screens = |reviews: Option<u32>| {
        let review = TabItem::new("Reviews").hint("F3");
        vec![
            TabItem::new("Fleet").hint("F2"),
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
    let facts = |connected, apps, percents: [u8; 2]| StatusFacts {
        connected,
        mains: vec![
            ("overbridge".into(), MainState::Passing),
            ("nix-home".into(), MainState::Failing),
            ("docs".into(), MainState::Running),
        ],
        apps,
        limits: ["5 h", "Week"]
            .into_iter()
            .zip(percents)
            .map(|(name, percent)| Limit {
                name: name.into(),
                percent,
            })
            .collect(),
    };
    [facts(true, 12, [62, 38]), facts(false, 0, [0, 100])]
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
                TitleBar::new(vec![TabItem::new("Fleet").hint("F2")], 0, theme)
                    // A specimen's close button must not close the real window.
                    .on_close_window(|_, _, _| {}),
            )
            .sidebar(size::SIDEBAR, pane("Sidebar"))
            .rail(plates)
            .thread(pane("Thread"))
            .work("Changes", size::DIFF_PANEL, pane("Changes"))
            .status(StatusBar::new(
                StatusFacts {
                    connected: !banner,
                    mains: Vec::new(),
                    apps: 0,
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

/// A sample diff pane over the fixture patch, which keeps its cursor and mode for as long as the gallery draws it.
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

/// What a terminal of the sample's size shows after the fixture bytes.
fn sample_screen() -> Snapshot {
    let mut screen = Screen::new(TERMINAL_COLUMNS, TERMINAL_ROWS, ScreenConfig::default());
    screen.feed(TERMINAL_OUTPUT);
    screen.snapshot()
}

/// A sample terminal over the fixture bytes, with no session behind it.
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

/// The section, one row a widget.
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
