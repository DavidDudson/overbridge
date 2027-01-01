//! The Armada screen: the picked armada's progress, order and remaining work.
//! `ArmadaPane` decides what is shown; this only draws it.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::{
    ARMADA_CLEAR_FOCUS, ARMADA_DONE, ARMADA_FOCUS, ARMADA_ITEM, ARMADA_LOWER, ARMADA_ORCHESTRATOR,
    ARMADA_PAUSE, ARMADA_PR, ARMADA_RAISE, ARMADA_RESUME, ARMADA_RETRY, ARMADA_ROW, ARMADA_SUMMARY,
    ARMADA_VIEW_DIAGRAM, ARMADA_VIEW_LIST, ControlId,
};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{
    ArmadaDetail, ArmadaPane, ArmadaPanel, ArmadaRow, EdgeKind, HIGHEST_PRIORITY, LOWEST_PRIORITY,
    SummaryLine, SummaryPrLine, WorkGraph,
};

use crate::actions;
use crate::click_log::Press as _;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::controls::segmented_control::SegmentedControl;
use crate::controls::view_header::{Control, OnPress, ViewHeader, button_width};
use crate::fonts::Typeset as _;
use crate::lines_view;
use crate::lucide::Lucide;
use crate::overlays::context_menu::{Entry, Item};
use crate::work_graph::{OnInput, controls, work_graph};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ArmadaInput {
    Select(String),
    TogglePause,
    Retry(String),
    Focus(String),
    ClearFocus,
    /// Steps down the order the armadas go in; negative raises it.
    Reprioritise(i32),
    /// By its node's place in the graph.
    Item(usize),
    Url(String),
    ToggleDone,
    Orchestrator,
    /// Between the armada's work and its summary.
    ToggleSummary,
    /// A summary row, by its place.
    Row(usize),
    Show(ArmadaPanel),
}

const PANELS: [(ArmadaPanel, Lucide, &str); 2] = [
    (ArmadaPanel::Diagram, Lucide::Workflow, "Diagram"),
    (ArmadaPanel::List, Lucide::ListChecks, "List"),
];
const PANEL_CONTROLS: [ControlId; PANELS.len()] = [ARMADA_VIEW_DIAGRAM, ARMADA_VIEW_LIST];
/// Two icon segments in the bar.
const PANEL_WIDTH: f32 = 70.0;

pub(crate) type OnArmada = Rc<dyn Fn(ArmadaInput, &mut Window, &mut App)>;

fn ink(token: Token, value: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_color(paint(theme, Some(token)))
        .child(value.into())
}

/// What every control of the screen is drawn with.
struct Ctx<'a> {
    theme: &'a Theme,
    on: &'a OnArmada,
    /// The server is unreachable, so nothing that changes it is offered.
    down: bool,
}

fn button(
    control: ControlId,
    id: impl Into<SharedString>,
    label: &'static str,
    send: ArmadaInput,
    ctx: &Ctx<'_>,
) -> Button {
    let on = Rc::clone(ctx.on);

    Button::new(id.into(), label, ctx.theme)
        .variant(Variant::Secondary)
        .disabled(ctx.down)
        .on_press(control, move |_, window, cx| {
            cx.stop_propagation();
            on(send.clone(), window, cx);
        })
}

fn centred(body: impl IntoIterator<Item = AnyElement>) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(f32::from(space::S12)))
        .children(body)
}

fn empty(theme: &Theme, on: &OnArmada) -> Div {
    centred([
        ink(Token::InkBright, "No armadas", theme)
            .typeset(text::TITLE)
            .into_any_element(),
        ink(
            Token::InkMuted,
            "An armada runs an epic or a set of tickets in dependency order.",
            theme,
        )
        .into_any_element(),
        ink(
            Token::InkMuted,
            "Start one from the orchestrator: \u{201c}run this epic\u{201d}.",
            theme,
        )
        .into_any_element(),
        button(
            ARMADA_ORCHESTRATOR,
            "armada-orchestrator",
            "Open orchestrator",
            ArmadaInput::Orchestrator,
            // switching screens needs no server
            &Ctx {
                theme,
                on,
                down: false,
            },
        )
        .into_any_element(),
    ])
}

fn cell(token: Token, value: impl Into<SharedString>, width: u16, theme: &Theme) -> Div {
    ink(token, value, theme)
        .flex_none()
        .w(px(f32::from(width)))
        .truncate()
}

/// The word and target say which item is the focus without the colour.
fn focus_mark(theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .child(
            Icon::new(Lucide::Target)
                .with_size(px(f32::from(size::PRIORITY_ICON)))
                .text_color(paint(theme, Some(Token::FocusItem))),
        )
        .child(ink(Token::FocusItem, "focus", theme))
}

/// Each is given the item's key when the row offers it.
fn buttons(
    index: usize,
    focus: Option<String>,
    retry: Option<String>,
    ctx: &Ctx<'_>,
) -> (Option<Button>, Option<Button>) {
    let focus = focus.map(|key| {
        button(
            ARMADA_FOCUS,
            format!("armada-focus-{index}"),
            "Focus",
            ArmadaInput::Focus(key),
            ctx,
        )
        .icon(Lucide::Target)
    });
    let retry = retry.map(|key| {
        button(
            ARMADA_RETRY,
            format!("armada-retry-{index}"),
            "Retry",
            ArmadaInput::Retry(key),
            ctx,
        )
    });

    (focus, retry)
}

fn pr_cell(
    index: usize,
    label: impl Into<SharedString>,
    url: Option<String>,
    ctx: &Ctx<'_>,
) -> AnyElement {
    let shown = cell(Token::InkBright, label, size::ITEM_PR, ctx.theme);
    let Some(url) = url else {
        return shown.into_any_element();
    };
    let on = Rc::clone(ctx.on);
    shown
        .underline()
        .id(("armada-pr", index))
        .clickable(ctx.theme)
        .on_press(ARMADA_PR, move |_, window, cx| {
            cx.stop_propagation();
            on(ArmadaInput::Url(url.clone()), window, cx);
        })
        .into_any_element()
}

fn table_row(row: ArmadaRow, ctx: &Ctx<'_>) -> AnyElement {
    let Ctx { theme, on, .. } = *ctx;
    let select = Rc::clone(on);
    let index = row.index;
    let focusable = row.focusable();
    let workspace = row.workspace.map_or_else(
        || {
            let none = if row.landed { "" } else { "none yet" };
            cell(Token::InkMuted, none, size::ITEM_WORKSPACE, theme).into_any_element()
        },
        |ws| {
            let on = Rc::clone(on);
            cell(Token::InkBright, ws, size::ITEM_WORKSPACE, theme)
                .id(("armada-ws", index))
                .clickable(theme)
                .on_press(ARMADA_ITEM, move |_, window, cx| {
                    cx.stop_propagation();
                    on(ArmadaInput::Item(index), window, cx);
                })
                .into_any_element()
        },
    );
    // an item with no PR keeps the column
    let no_pr = row
        .pr
        .is_none()
        .then(|| cell(Token::InkMuted, "", size::ITEM_PR, theme));
    let pr = row.pr.map(|(label, url)| pr_cell(index, label, url, ctx));
    let (number_ink, title_ink) = if row.focus {
        (Token::FocusItem, Token::FocusItem)
    } else {
        (Token::InkMuted, Token::InkBright)
    };
    let mark = row.focus.then(|| focus_mark(theme));
    let (focus, retry) = buttons(
        index,
        focusable.then(|| row.key.clone()),
        row.retry.then_some(row.key),
        ctx,
    );

    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S8)))
        .py(px(f32::from(space::S4)))
        .child(cell(number_ink, row.number, size::ITEM_NUMBER, theme))
        .child(
            ink(title_ink, row.title, theme)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .child(cell(
            row.state.token,
            row.state.text,
            size::ITEM_STATE,
            theme,
        ))
        .child(
            ink(Token::Ink, row.why, theme)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .child(workspace)
        .children(pr)
        .children(no_pr)
        .child(
            div()
                .flex_none()
                .w(px(f32::from(size::ITEM_FOCUS)))
                .children(focus)
                .children(mark),
        )
        .child(
            div()
                .flex_none()
                .w(px(f32::from(size::ITEM_RETRY)))
                .children(retry),
        )
        .id(("armada-item", index))
        .clickable(theme)
        .on_press(ARMADA_ITEM, move |_, window, cx| {
            select(ArmadaInput::Item(index), window, cx);
        })
        .into_any_element()
}

/// A header button, off while the server is down.
fn action(
    control: ControlId,
    id: &'static str,
    label: &'static str,
    send: ArmadaInput,
    ctx: &Ctx<'_>,
) -> Control {
    let off = ctx.down.then_some(actions::DOWN);
    action_unless(off, (id, control), label, send, ctx)
}

fn action_unless(
    off: Option<&'static str>,
    (id, pressed): (&'static str, ControlId),
    label: &'static str,
    send: ArmadaInput,
    ctx: &Ctx<'_>,
) -> Control {
    let on = Rc::clone(ctx.on);
    let press: OnPress = Rc::new(move |window, cx| on(send.clone(), window, cx));
    let mut control = Control::button((id, pressed), label.to_owned(), None, ctx.theme, &press);
    if let Some(reason) = off {
        control.inline = Button::new(id, label, ctx.theme)
            .variant(Variant::Ghost)
            .in_bar()
            .disabled(true)
            .into_any_element();
        control.entries = vec![Entry::Item(Item::new(label).disabled(reason))];
    }
    control
}

/// The armada's priority between the steps that move it; 1 is first.
fn priority_controls(detail: &ArmadaDetail, ctx: &Ctx<'_>) -> [Control; 3] {
    let label = format!("Priority {}", detail.priority);
    let shown = Control {
        width: button_width(&label),
        inline: ink(Token::Ink, label.clone(), ctx.theme)
            .typeset(text::LABEL_STRONG)
            .into_any_element(),
        entries: vec![Entry::Header(label.into())],
    };
    let step = |control, id, label, by, end, at_end| {
        let off = ctx
            .down
            .then_some(actions::DOWN)
            .or_else(|| (detail.priority == end).then_some(at_end));

        action_unless(
            off,
            (id, control),
            label,
            ArmadaInput::Reprioritise(by),
            ctx,
        )
    };

    [
        step(
            ARMADA_RAISE,
            "armada-raise",
            "Raise",
            -1,
            HIGHEST_PRIORITY,
            "already first",
        ),
        shown,
        step(
            ARMADA_LOWER,
            "armada-lower",
            "Lower",
            1,
            LOWEST_PRIORITY,
            "already last",
        ),
    ]
}

/// Reads only, so a down server leaves it on.
fn summary_toggle(shown: bool, ctx: &Ctx<'_>) -> Control {
    let label = if shown { "Work" } else { "Summary" };

    action_unless(
        None,
        ("armada-summary", ARMADA_SUMMARY),
        label,
        ArmadaInput::ToggleSummary,
        ctx,
    )
}

/// Reads only, so a down server leaves it on.
fn done_toggle(shown: bool, ctx: &Ctx<'_>) -> Control {
    let label = if shown { "Hide done" } else { "Show done" };

    action_unless(
        None,
        ("armada-done", ARMADA_DONE),
        label,
        ArmadaInput::ToggleDone,
        ctx,
    )
}

/// The two panels as icon segments, and as entries in the menu. Reads only, so a down server leaves it on.
fn panel_control(shown: ArmadaPanel, ctx: &Ctx<'_>) -> Control {
    let entries = PANELS
        .iter()
        .zip(PANEL_CONTROLS)
        .map(|(&(panel, _, name), control)| {
            let on = Rc::clone(ctx.on);
            let item = Item::new(name).checked(panel == shown);
            Entry::Item(item.on_press(control, move |window, cx| {
                on(ArmadaInput::Show(panel), window, cx);
            }))
        })
        .collect();
    let on = Rc::clone(ctx.on);
    let segments = SegmentedControl::icons(
        "armada-view",
        PANELS.map(|(_, icon, name)| (icon, name)),
        usize::from(shown == ArmadaPanel::List),
        ctx.theme,
    )
    .in_bar()
    .on_press(&PANEL_CONTROLS, move |index, window, cx| {
        if let Some(&(panel, ..)) = PANELS.get(index) {
            on(ArmadaInput::Show(panel), window, cx);
        }
    });

    Control {
        width: PANEL_WIDTH,
        // a click leaves the keyboard where it is, so the screen's keys still work
        inline: div()
            .debug_selector(|| "armada-view".to_owned())
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .child(segments)
            .into_any_element(),
        entries,
    }
}

/// The name, then what is done to the armada and its graph.
fn header(
    detail: &ArmadaDetail,
    (shows_done, panel): (bool, ArmadaPanel),
    ctx: &Ctx<'_>,
    zoom: Control,
) -> ViewHeader {
    let theme = ctx.theme;
    let name = Control {
        width: button_width(&detail.name),
        inline: ink(Token::InkBright, detail.name.clone(), theme)
            .typeset(text::LABEL_STRONG)
            .into_any_element(),
        entries: vec![Entry::Header(detail.name.clone().into())],
    };
    let pause = (!detail.finished).then(|| {
        let label = if detail.paused { "Resume" } else { "Pause" };
        let control = if detail.paused {
            ARMADA_RESUME
        } else {
            ARMADA_PAUSE
        };
        action(
            control,
            "armada-pause",
            label,
            ArmadaInput::TogglePause,
            ctx,
        )
    });
    let clear = detail.focused.then(|| {
        let send = ArmadaInput::ClearFocus;
        action(
            ARMADA_CLEAR_FOCUS,
            "armada-clear-focus",
            "Clear focus",
            send,
            ctx,
        )
    });
    let lime = if detail.focused {
        " \u{b7} lime: the focus item"
    } else {
        ""
    };

    let priority = (!detail.finished).then(|| priority_controls(detail, ctx));

    let done = (detail.done > 0).then(|| done_toggle(shows_done, ctx));
    // only the diagram zooms and reads left to right
    let (zoom, order) = match panel {
        ArmadaPanel::Diagram => (Some(zoom), " \u{b7} left lands first"),
        ArmadaPanel::List => (None, ""),
    };

    ViewHeader {
        controls: [
            Some(name),
            Some(panel_control(panel, ctx)),
            Some(summary_toggle(false, ctx)),
            done,
            pause,
            clear,
        ]
        .into_iter()
        .flatten()
        .chain(priority.into_iter().flatten())
        .chain(zoom)
        .collect(),
        hint: Some(format!("{}{order}{lime}", detail.state)),
        ..ViewHeader::default()
    }
}

fn stats(detail: &ArmadaDetail, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_wrap()
        .gap(px(f32::from(space::S16)))
        .p(px(f32::from(space::S8)))
        .children(
            detail
                .stats
                .iter()
                .map(|stat| ink(stat.token, stat.text.clone(), theme)),
        )
}

fn work(detail: ArmadaDetail, ctx: &Ctx<'_>) -> Div {
    let Ctx { theme, .. } = *ctx;
    let remove = detail.finished.then(|| {
        ink(
            Token::InkMuted,
            "Right-click it in the list to remove it.",
            theme,
        )
        .p(px(f32::from(space::S8)))
    });
    let rows = detail.rows.into_iter().map(|row| table_row(row, ctx));

    div().flex().flex_col().children(rows).children(remove)
}

fn summary_header(name: String, closed: bool, ctx: &Ctx<'_>) -> ViewHeader {
    let title = Control {
        width: button_width(&name),
        inline: ink(Token::InkBright, name.clone(), ctx.theme)
            .typeset(text::LABEL_STRONG)
            .into_any_element(),
        entries: vec![Entry::Header(name.into())],
    };
    let toggle = (!closed).then(|| summary_toggle(true, ctx));
    let hint = if closed { "Closed" } else { "Summary" };

    ViewHeader {
        controls: std::iter::once(title).chain(toggle).collect(),
        hint: Some(hint.to_owned()),
        ..ViewHeader::default()
    }
}

fn summary_pr(row: usize, place: usize, pr: SummaryPrLine, ctx: &Ctx<'_>) -> AnyElement {
    let theme = ctx.theme;
    let label = cell(Token::InkBright, pr.label, size::ITEM_PR, theme);
    let label = match pr.url {
        Some(url) => {
            let on = Rc::clone(ctx.on);
            label
                .underline()
                .id(SharedString::from(format!(
                    "armada-summary-pr-{row}-{place}"
                )))
                .clickable(theme)
                .on_press(ARMADA_PR, move |_, window, cx| {
                    cx.stop_propagation();
                    on(ArmadaInput::Url(url.clone()), window, cx);
                })
                .into_any_element()
        }
        None => label.into_any_element(),
    };

    div()
        .flex()
        .gap(px(f32::from(space::S4)))
        .child(label)
        .child(ink(pr.state.token, pr.state.text, theme))
        .into_any_element()
}

/// The ticket and its figures, then its PRs and what it waits on.
fn summary_row(index: usize, row: SummaryLine, ctx: &Ctx<'_>) -> AnyElement {
    let theme = ctx.theme;
    let open = Rc::clone(ctx.on);
    let workspace = row.workspace.map(|ws| {
        let shown = if row.removed {
            format!("{ws} \u{b7} removed")
        } else {
            ws
        };
        ink(Token::InkMuted, shown, theme).flex_none()
    });
    let first = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .child(cell(Token::InkMuted, row.number, size::ITEM_NUMBER, theme))
        .child(
            ink(Token::InkBright, row.title, theme)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .child(cell(
            row.state.token,
            row.state.text,
            size::ITEM_STATE,
            theme,
        ))
        .children(workspace);
    let second = div()
        .flex()
        .flex_wrap()
        .gap(px(f32::from(space::S12)))
        .pl(px(f32::from(size::ITEM_NUMBER) + f32::from(space::S8)))
        .child(ink(
            row.steps.token,
            format!("steps {}", row.steps.text),
            theme,
        ))
        .child(ink(
            row.checks.token,
            format!("checks {}", row.checks.text),
            theme,
        ))
        .child(ink(Token::Ink, format!("tokens {}", row.tokens), theme))
        .child(ink(Token::Ink, format!("took {}", row.took), theme))
        .child(ink(Token::Ink, row.cost, theme))
        .children(
            row.prs
                .into_iter()
                .enumerate()
                .map(|(place, pr)| summary_pr(index, place, pr, ctx)),
        )
        .children((!row.needs.is_empty()).then(|| ink(Token::StatusAttention, row.needs, theme)));

    div()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S4)))
        .px(px(f32::from(space::S8)))
        .py(px(f32::from(space::S6)))
        .child(first)
        .child(second)
        .id(("armada-summary-row", index))
        .clickable(theme)
        .on_press(ARMADA_ROW, move |_, window, cx| {
            open(ArmadaInput::Row(index), window, cx);
        })
        .into_any_element()
}

fn summary(pane: &ArmadaPane, ctx: &Ctx<'_>, draw: &dyn Fn(ViewHeader) -> Div) -> Div {
    let theme = ctx.theme;
    let main = div().flex().flex_col().flex_1().min_w_0().h_full();
    let Some(view) = pane.summary() else {
        let reading = pane.errors().next().is_none();
        // a failed read must still leave the way back to the work
        let head = pane
            .selected()
            .map(|name| draw(summary_header(name.to_owned(), pane.is_closed(), ctx)));
        return main
            .children(head)
            .children(reading.then(|| ink(Token::InkMuted, "Reading the summary", theme)));
    };
    let totals = div()
        .flex()
        .flex_wrap()
        .gap(px(f32::from(space::S16)))
        .p(px(f32::from(space::S8)))
        .children(
            view.totals
                .into_iter()
                .map(|total| ink(total.token, total.text, theme)),
        );

    main.child(draw(summary_header(view.name, view.closed, ctx)))
        .child(totals)
        .child(
            div()
                .id("armada-summary-rows")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(
                    view.rows
                        .into_iter()
                        .enumerate()
                        .map(|(index, row)| summary_row(index, row, ctx)),
                ),
        )
}

/// The picked panel at full height.
fn panel(
    pane: &ArmadaPane,
    (detail, graph): (ArmadaDetail, WorkGraph),
    ctx: &Ctx<'_>,
    input: &OnInput,
) -> Div {
    let theme = ctx.theme;
    let body = match pane.panel() {
        ArmadaPanel::Diagram => div()
            .debug_selector(|| "armada-diagram".to_owned())
            .flex_1()
            .min_h_0()
            .child(work_graph(
                graph,
                *pane.graph_view(),
                theme,
                input,
                &[EdgeKind::Waits, EdgeKind::Finished],
            ))
            .into_any_element(),
        ArmadaPanel::List => div()
            .id("armada-work")
            .debug_selector(|| "armada-work".to_owned())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(work(detail, ctx))
            .into_any_element(),
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .border_t_1()
        .border_color(paint(theme, Some(Token::Line)))
        .child(body)
}

/// Where the screen's pointer input goes, and how its header is drawn.
#[derive(Clone, Copy)]
pub(crate) struct Hands<'a> {
    pub(crate) input: &'a OnInput,
    pub(crate) on: &'a OnArmada,
    pub(crate) draw: &'a dyn Fn(ViewHeader) -> Div,
}

pub(crate) fn screen(
    pane: &ArmadaPane,
    down: bool,
    theme: &Theme,
    hands: &Hands<'_>,
) -> AnyElement {
    let &Hands { input, on, draw } = hands;
    for error in pane.errors() {
        lines_view::fault(error);
    }
    let Some(sections) = pane.sections() else {
        let reading = pane.errors().next().is_none();
        return centred(
            reading.then(|| ink(Token::InkMuted, "Reading armadas", theme).into_any_element()),
        )
        .into_any_element();
    };
    if sections.is_empty() {
        return empty(theme, on).into_any_element();
    }
    let ctx = Ctx { theme, on, down };
    let work_of = pane.detail().zip(pane.graph());
    let work_of = work_of.filter(|_| !pane.shows_summary());
    let summed = pane.shows_summary().then(|| summary(pane, &ctx, draw));
    let main = work_of.map(|(detail, graph)| {
        let view = *pane.graph_view();

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(draw(header(
                &detail,
                (pane.shows_done(), pane.panel()),
                &ctx,
                controls(theme, &view, input),
            )))
            .child(stats(&detail, theme))
            .child(panel(pane, (detail, graph), &ctx, input))
    });

    div()
        .flex()
        .size_full()
        .children(main)
        .children(summed)
        .into_any_element()
}
