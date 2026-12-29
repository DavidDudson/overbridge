use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use jiff::tz::TimeZone;
use ob_gui_api::control_ids::{
    ControlId, RUNNING_CANCEL_STOP, RUNNING_CONFIRM_STOP, RUNNING_FILTER, RUNNING_GO_TO,
    RUNNING_OPEN, RUNNING_SELECT, RUNNING_SORT, RUNNING_STOP_LEFTOVER,
};
use ob_gui_api::metrics::{running, space, text};
use ob_gui_api::{Theme, Token};

use crate::apps_menu::Row;
use crate::click_log::Press as _;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::controls::view_header::{Control, OnPress, ViewHeader, button_width};
use crate::fonts::Typeset as _;
use crate::layout::PanelPlace;
use crate::lines_view;
use crate::resource_icon::resource_label;
use crate::running::{Destination, Entry, Intent, Running, starter_name};
use crate::running_list;
use crate::running_panel_view::{self, Panel};
use crate::status_bar;

pub(crate) type OnIntent = Rc<dyn Fn(Intent, &mut Window, &mut App)>;

fn line() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S8)))
        .py(px(f32::from(space::S6)))
}

fn cells(
    [
        app,
        port,
        owner,
        started,
        started_at,
        status,
        problem,
        actions,
    ]: [Div; 8],
    figures: [Div; 3],
    gpu: Option<Div>,
) -> Div {
    let [cpu, memory, up] = figures;
    line()
        .child(app.flex_1().min_w(px(running::APP_MIN)).truncate())
        .child(port.w(px(running::PORT)))
        .child(owner.w(px(running::OWNER)).min_w_0().truncate())
        .child(started.w(px(running::STARTED)).flex_none().truncate())
        .child(started_at.w(px(running::STARTED_AT)).flex_none().truncate())
        .child(cpu.w(px(running::CPU)).flex_none())
        .child(memory.w(px(running::MEMORY)).flex_none())
        .children(gpu.map(|gpu| gpu.w(px(running::CPU)).flex_none()))
        .child(up.w(px(running::UP)).flex_none())
        .child(status.w(px(running::STATUS)).min_w_0().truncate())
        .child(problem.w(px(running::PROBLEM)).min_w_0().truncate())
        .child(
            actions
                .w(px(running::ACTIONS))
                .flex_none()
                .flex()
                .justify_end()
                .gap(px(f32::from(space::S6))),
        )
}

fn headings(running: &Running, theme: &Theme, on_intent: &OnIntent) -> Div {
    let [
        app,
        port,
        owner,
        started,
        started_at,
        cpu,
        memory,
        up,
        status,
        problem,
        gpu,
    ] = running.headings().map(|(at, label)| {
        let on_intent = Rc::clone(on_intent);
        let head = resource_label(running_list::resource_of(at), label, theme)
            .text_color(paint(theme, Some(Token::InkMuted)))
            .id(("running-head", at))
            .clickable(theme)
            .on_press(RUNNING_SORT, move |_, window, cx| {
                on_intent(Intent::Sort(at), window, cx);
            });

        div().child(head)
    });

    cells(
        [
            app,
            port,
            owner,
            started,
            started_at,
            status,
            problem,
            div(),
        ],
        [cpu, memory, up],
        running.reads_gpu().then_some(gpu),
    )
}

fn chips(running: &Running, theme: &Theme, on_intent: &OnIntent) -> Vec<Control> {
    running
        .chips()
        .into_iter()
        .map(|(chip, count, on)| {
            let on_intent = Rc::clone(on_intent);
            let press: OnPress =
                Rc::new(move |window, cx| on_intent(Intent::Filter(chip), window, cx));

            Control::button(
                (chip.label(), RUNNING_FILTER),
                format!("{} {count}", chip.label()),
                Some(on),
                theme,
                &press,
            )
        })
        .collect()
}

/// The chips, then what runs and the button that stops the left-over apps.
pub(crate) fn header(
    shown: &RunningScreen,
    down: bool,
    theme: &Theme,
    on_intent: &OnIntent,
) -> ViewHeader {
    let running = &shown.model;
    let Some(count) = count_line(running) else {
        return ViewHeader::default();
    };
    let width = button_width(&count);
    let said = ink(Token::InkBright, count, theme)
        .typeset(text::LABEL_STRONG)
        .into_any_element();

    ViewHeader {
        controls: chips(running, theme, on_intent),
        end: std::iter::once((width, said))
            .chain(stop_left(running, down, theme, on_intent))
            .collect(),
        ..ViewHeader::default()
    }
}

fn ink(token: Token, value: impl Into<String>, theme: &Theme) -> Div {
    div()
        .text_color(paint(theme, Some(token)))
        .child(value.into())
}

fn button(
    (id, control): ((&'static str, usize), ControlId),
    label: &'static str,
    intent: Intent,
    theme: &Theme,
    on_intent: &OnIntent,
) -> Button {
    let on_intent = Rc::clone(on_intent);

    Button::new(id, label, theme)
        .in_bar()
        .on_press(control, move |_, window, cx| {
            on_intent(intent.clone(), window, cx);
        })
}

struct Look<'a> {
    now_ms: u64,
    zone: TimeZone,
    cursor: Option<usize>,
    down: bool,
    gpu: bool,
    theme: &'a Theme,
    on_intent: &'a OnIntent,
}

/// A button's click would reach its row too and be recorded twice, so this stops it there and
/// selects the row itself.
fn row_button_intent(row: &Row, on_intent: &OnIntent) -> OnIntent {
    let on_intent = Rc::clone(on_intent);
    let row = row.clone();

    Rc::new(move |intent, window, cx| {
        cx.stop_propagation();
        on_intent(Intent::Select(Box::new(row.clone())), window, cx);
        on_intent(intent, window, cx);
    })
}

fn entry_row(index: usize, entry: &Entry, look: &Look<'_>) -> impl IntoElement + use<> {
    let &Look {
        now_ms,
        cursor,
        down,
        theme,
        on_intent,
        gpu,
        ..
    } = look;
    let app = &entry.app;
    let pressed = row_button_intent(app, on_intent);
    let open = app.url.clone().map(|url| {
        button(
            (("running-open", index), RUNNING_OPEN),
            "Open",
            Intent::Open(url),
            theme,
            &pressed,
        )
    });
    let toggle = button(
        (("running-toggle", index), app.toggle.control()),
        app.toggle.label(),
        Intent::Toggle(Box::new(app.clone())),
        theme,
        &pressed,
    )
    .disabled(down || app.blocked);
    let go = entry.goes_to.clone().map(|ws| {
        button(
            (("running-go", index), RUNNING_GO_TO),
            match ws {
                Destination::Workspace(_) => "Go to workspace",
                Destination::Repo(_) => "Go to repo",
            },
            Intent::GoTo(ws),
            theme,
            &pressed,
        )
    });
    let state = if app.on { Token::Ink } else { Token::InkMuted };
    let select = {
        let on_intent = Rc::clone(on_intent);
        let row = app.clone();

        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            on_intent(Intent::Select(Box::new(row.clone())), window, cx);
        }
    };

    let figures = entry
        .figures
        .clone()
        .map_or_else(Default::default, |found| {
            [found.cpu, found.memory, found.up]
        });
    let gpu = gpu.then(|| {
        let read = entry.figures.as_ref().map(|found| found.gpu.clone());
        ink(Token::Ink, read.unwrap_or_default(), theme)
    });

    cells(
        [
            ink(Token::InkBright, app.label.clone(), theme).typeset(text::LABEL_STRONG),
            ink(
                Token::InkMuted,
                app.port.map_or_else(String::new, |port| format!(":{port}")),
                theme,
            ),
            ink(Token::Ink, entry.owner.clone(), theme),
            ink(
                Token::InkMuted,
                starter_name(entry.started_by).unwrap_or_default(),
                theme,
            ),
            ink(Token::InkMuted, entry.started_at(now_ms, &look.zone), theme),
            ink(state, app.state, theme),
            ink(Token::InkMuted, logged(entry.problem), theme),
            div().children(open).child(toggle).children(go),
        ],
        figures.map(|figure| ink(Token::Ink, figure, theme)),
        gpu,
    )
    .id(("running-row", index))
    .clickable_unless(Some(index) == cursor, theme)
    .on_press(RUNNING_SELECT, select)
    .bg(paint(
        theme,
        Some(if Some(index) == cursor {
            Token::Selected
        } else {
            Token::Deck
        }),
    ))
}

/// The cell stays empty; the status bar's icon shows why.
fn logged(problem: Option<&str>) -> String {
    if let Some(problem) = problem {
        lines_view::fault(problem);
    }
    String::new()
}

fn confirm(asking: &[Entry], look: &Look<'_>) -> Div {
    let &Look {
        down,
        theme,
        on_intent,
        ..
    } = look;
    let said = |token: Token, value: String| ink(token, value, theme).px(px(f32::from(space::S8)));

    div()
        .flex()
        .flex_col()
        .child(said(
            Token::InkBright,
            if asking.len() == 1 {
                "Stop 1 app?".to_owned()
            } else {
                format!("Stop {} apps?", asking.len())
            },
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .children(asking.iter().map(|entry| {
                    said(Token::Ink, format!("{} · {}", entry.owner, entry.app.label))
                }))
                .id("running-confirm-list")
                .max_h(px(running::SAID_MAX))
                .overflow_y_scroll(),
        )
        .child(
            line()
                .child(
                    button(
                        (("running-confirm", 0), RUNNING_CONFIRM_STOP),
                        "Stop",
                        Intent::Confirm,
                        theme,
                        on_intent,
                    )
                    .disabled(down),
                )
                .child(button(
                    (("running-cancel", 0), RUNNING_CANCEL_STOP),
                    "Cancel",
                    Intent::Cancel,
                    theme,
                    on_intent,
                )),
        )
}

#[derive(Default)]
pub(crate) struct RunningScreen {
    pub(crate) model: Running,
    pub(crate) scroll: ScrollHandle,
    pub(crate) log_scroll: ScrollHandle,
}

impl RunningScreen {
    pub(crate) fn follow(&self) {
        if let Some(cursor) = self.model.cursor() {
            self.scroll.scroll_to_item(cursor);
        }
    }
}

fn count_line(running: &Running) -> Option<String> {
    let total = running.total_memory();

    running.count().map(|apps| {
        let apps = match apps {
            1 => "1 app running".to_owned(),
            many => format!("{many} apps running"),
        };

        match &total {
            Some(total) => format!("{apps}, {total}"),
            None => apps,
        }
    })
}

fn stop_left(
    running: &Running,
    down: bool,
    theme: &Theme,
    on_intent: &OnIntent,
) -> Option<(f32, AnyElement)> {
    let left = running.left_over().len();

    (left > 0 && running.asking().is_empty()).then(|| {
        let label = format!("Stop {left} leftover");
        let width = button_width(&label);
        let button = Button::new(("running-stop-left", 0_usize), label, theme)
            .in_bar()
            .on_press(RUNNING_STOP_LEFTOVER, {
                let on_intent = Rc::clone(on_intent);
                move |_, window, cx| on_intent(Intent::AskStop, window, cx)
            })
            .disabled(down);

        (width, button.into_any_element())
    })
}

pub(crate) fn screen(
    shown: &RunningScreen,
    down: bool,
    place: PanelPlace,
    theme: &Theme,
    on_intent: &OnIntent,
) -> impl IntoElement + use<> {
    let running = &shown.model;
    let scroll = &shown.scroll;
    let selected = running.selected();
    let panel = selected.as_ref().map(|entry| {
        running_panel_view::panel(&Panel {
            entry,
            log: running.log_of(&entry.app.log),
            scroll: &shown.log_scroll,
            down,
            place,
            theme,
            on_intent,
        })
    });
    let cursor = running.cursor();
    let entries = running.entries();
    let look = Look {
        now_ms: status_bar::epoch_ms(),
        zone: TimeZone::system(),
        cursor,
        down,
        theme,
        on_intent,
        gpu: running.reads_gpu(),
    };
    let rows: Vec<_> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| entry_row(index, entry, &look))
        .collect();
    let said = |token: Token, value: String| ink(token, value, theme).px(px(f32::from(space::S8)));

    let asking = running.asking();
    let table = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .p(px(f32::from(space::S8)))
        .children((!asking.is_empty()).then(|| confirm(&asking, &look)))
        .child(headings(running, theme, on_intent))
        .child(
            div()
                .id("running-rows")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .children(rows)
                .children(
                    running
                        .note()
                        .map(|note| said(Token::InkMuted, note.to_owned())),
                ),
        );
    for problem in running.problems() {
        lines_view::fault(&problem);
    }
    let frame = div().flex_1().min_h_0().flex();
    let frame = match place {
        PanelPlace::Beside => frame,
        PanelPlace::Below => frame.flex_col(),
    };

    frame.child(table).children(panel)
}
