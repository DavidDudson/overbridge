//! The Armada screen: the armadas on the left, the picked one's progress, order and remaining work on the right.
//! `ArmadaPane` decides what is shown; this only draws it.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{
    ArmadaDetail, ArmadaEntry, ArmadaPane, ArmadaRow, EdgeKind, HIGHEST_PRIORITY, LOWEST_PRIORITY,
};

use crate::actions;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::controls::view_header::{Control, OnPress, ViewHeader, button_width};
use crate::fonts::Typeset as _;
use crate::lines_view;
use crate::lucide::Lucide;
use crate::overlays::context_menu::{Entry, Item};
use crate::work_graph::{OnInput, controls, work_graph};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ArmadaInput {
    Select(String),
    TogglePause,
    Retry(String),
    Focus(String),
    ClearFocus,
    /// Steps down the order the armadas go in; negative raises it.
    Reprioritise(i32),
    /// By its place among the armada's items.
    Item(usize),
    Url(String),
    ToggleLanded,
    Orchestrator,
}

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
    id: impl Into<SharedString>,
    label: &'static str,
    send: ArmadaInput,
    ctx: &Ctx<'_>,
) -> Button {
    let on = Rc::clone(ctx.on);

    Button::new(id.into(), label, ctx.theme)
        .variant(Variant::Secondary)
        .disabled(ctx.down)
        .on_click(move |_, window, cx| {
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

fn entry(index: usize, entry: ArmadaEntry, theme: &Theme, on: &OnArmada) -> AnyElement {
    let on = Rc::clone(on);
    let line = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S8)))
        .py(px(f32::from(space::S6)))
        .child(
            ink(Token::InkBright, entry.name.clone(), theme)
                .flex_1()
                .truncate(),
        )
        .child(ink(Token::InkMuted, entry.count, theme))
        .children(
            entry
                .word
                .map(|word| ink(word.token, word.text, theme).flex_none()),
        );
    if !entry.readable {
        return line.into_any_element();
    }
    let name = entry.name;

    line.id(("armada-entry", index))
        .clickable_unless(entry.selected, theme)
        .on_click(move |_, window, cx| on(ArmadaInput::Select(name.clone()), window, cx))
        .bg(paint(
            theme,
            Some(if entry.selected {
                Token::Selected
            } else {
                Token::Deck
            }),
        ))
        .into_any_element()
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
            format!("armada-focus-{index}"),
            "Focus",
            ArmadaInput::Focus(key),
            ctx,
        )
        .icon(Lucide::Target)
    });
    let retry = retry.map(|key| {
        button(
            format!("armada-retry-{index}"),
            "Retry",
            ArmadaInput::Retry(key),
            ctx,
        )
    });

    (focus, retry)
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
                .on_click(move |_, window, cx| {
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
    let pr = row.pr.map(|(label, url)| {
        let shown = cell(Token::InkBright, label, size::ITEM_PR, theme);
        match url {
            Some(url) => {
                let on = Rc::clone(on);
                shown
                    .underline()
                    .id(("armada-pr", index))
                    .clickable(theme)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        on(ArmadaInput::Url(url.clone()), window, cx);
                    })
                    .into_any_element()
            }
            None => shown.into_any_element(),
        }
    });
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
        .on_click(move |_, window, cx| select(ArmadaInput::Item(index), window, cx))
        .into_any_element()
}

/// A header button, off while the server is down.
fn action(id: &'static str, label: &'static str, send: ArmadaInput, ctx: &Ctx<'_>) -> Control {
    action_unless(ctx.down.then_some(actions::DOWN), id, label, send, ctx)
}

fn action_unless(
    off: Option<&'static str>,
    id: &'static str,
    label: &'static str,
    send: ArmadaInput,
    ctx: &Ctx<'_>,
) -> Control {
    let on = Rc::clone(ctx.on);
    let press: OnPress = Rc::new(move |window, cx| on(send.clone(), window, cx));
    let mut control = Control::button(id, label.to_owned(), None, ctx.theme, &press);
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
    let step = |id, label, by, end, at_end| {
        let off = ctx
            .down
            .then_some(actions::DOWN)
            .or_else(|| (detail.priority == end).then_some(at_end));

        action_unless(off, id, label, ArmadaInput::Reprioritise(by), ctx)
    };

    [
        step(
            "armada-raise",
            "Raise",
            -1,
            HIGHEST_PRIORITY,
            "already first",
        ),
        shown,
        step("armada-lower", "Lower", 1, LOWEST_PRIORITY, "already last"),
    ]
}

/// The name, then what is done to the armada and its graph.
fn header(detail: &ArmadaDetail, ctx: &Ctx<'_>, zoom: Control) -> ViewHeader {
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
        action("armada-pause", label, ArmadaInput::TogglePause, ctx)
    });
    let clear = detail.focused.then(|| {
        let send = ArmadaInput::ClearFocus;
        action("armada-clear-focus", "Clear focus", send, ctx)
    });
    let lime = if detail.focused {
        " \u{b7} lime: the focus item"
    } else {
        ""
    };

    let priority = (!detail.finished).then(|| priority_controls(detail, ctx));

    ViewHeader {
        controls: [Some(name), pause, clear]
            .into_iter()
            .flatten()
            .chain(priority.into_iter().flatten())
            .chain([zoom])
            .collect(),
        hint: Some(format!("{} \u{b7} left lands first{lime}", detail.state)),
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

fn work(pane: &ArmadaPane, detail: ArmadaDetail, ctx: &Ctx<'_>) -> Div {
    let Ctx { theme, on, .. } = *ctx;
    let title = if detail.finished {
        format!("Items {}", detail.rows.len())
    } else {
        format!("Remaining {}", detail.rows.len())
    };
    let fold = (detail.folded > 0).then(|| {
        let on = Rc::clone(on);
        let mark = if pane.shows_landed() {
            "\u{25be}"
        } else {
            "\u{25b8}"
        };
        ink(
            Token::InkMuted,
            format!("{mark} {} landed", detail.folded),
            theme,
        )
        .px(px(f32::from(space::S8)))
        .py(px(f32::from(space::S4)))
        .id("armada-landed")
        .clickable(theme)
        .on_click(move |_, window, cx| on(ArmadaInput::ToggleLanded, window, cx))
    });
    let remove = detail.finished.then(|| {
        ink(
            Token::InkMuted,
            format!("Remove it with `overbridge armada rm {}`.", detail.name),
            theme,
        )
        .p(px(f32::from(space::S8)))
    });
    let rows = detail
        .rows
        .into_iter()
        .chain(detail.landed_rows)
        .map(|row| table_row(row, ctx));

    div()
        .flex()
        .flex_col()
        .child(
            ink(Token::InkBright, title, theme)
                .typeset(text::LABEL_STRONG)
                .px(px(f32::from(space::S8))),
        )
        .children(rows)
        .children(fold)
        .children(remove)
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
    let Some(entries) = pane.entries() else {
        let reading = pane.errors().next().is_none();
        return centred(
            reading.then(|| ink(Token::InkMuted, "Reading armadas", theme).into_any_element()),
        )
        .into_any_element();
    };
    if entries.is_empty() {
        return empty(theme, on).into_any_element();
    }
    let list = div()
        .id("armada-list")
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(f32::from(size::STEP_NAME)))
        .h_full()
        .border_r_1()
        .border_color(paint(theme, Some(Token::Line)))
        .child(
            ink(Token::InkBright, "Armadas", theme)
                .typeset(text::LABEL_STRONG)
                .p(px(f32::from(space::S8))),
        )
        .children(
            entries
                .into_iter()
                .enumerate()
                .map(|(index, found)| entry(index, found, theme, on)),
        );
    let ctx = Ctx { theme, on, down };
    let main = pane.detail().zip(pane.graph()).map(|(detail, graph)| {
        let view = *pane.graph_view();

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(draw(header(&detail, &ctx, controls(theme, &view, input))))
            .child(stats(&detail, theme))
            .child(div().flex_1().min_h_0().child(work_graph(
                graph,
                view,
                theme,
                input,
                &[EdgeKind::Waits, EdgeKind::Finished],
            )))
            .child(
                div()
                    .id("armada-work")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(work(pane, detail, &ctx)),
            )
    });

    div()
        .flex()
        .size_full()
        .child(list)
        .children(main)
        .into_any_element()
}
