//! Draws the Inbox panel; what it says is decided in `inbox_panel`.

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::{
    INBOX_PANEL_AGAIN, INBOX_PANEL_HIDE, INBOX_PANEL_ROW, INBOX_PANEL_WATCH,
};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};
use std::rc::Rc;

use crate::click_log::Press as _;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::inbox_panel::{Body, Handled, Message, Panel, WatchLine};
use crate::indicators::Kind;
use crate::lucide::Lucide;
use crate::more_menu::Row as MoreRow;
use crate::state_glyph::StateGlyph;

/// A press on a row, with its id, whether it was open and where it leads.
pub(crate) type OnRow = Rc<dyn Fn(&str, bool, Handled, &mut Window, &mut App)>;

/// A press on "Try again", with the message's id.
pub(crate) type OnAgain = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// What the presses on a message do.
pub(crate) struct Presses {
    pub(crate) row: OnRow,
    pub(crate) again: OnAgain,
}

fn again(id: &str, theme: &Theme, on_again: OnAgain) -> Div {
    let name = format!("inbox-again-{id}");
    let selector = name.clone();
    let id = id.to_owned();

    div()
        .debug_selector(move || selector)
        .flex()
        .pt(px(f32::from(space::S4)))
        .child(
            Button::new(gpui::SharedString::from(name), "Try again", theme).on_press(
                INBOX_PANEL_AGAIN,
                move |_, window, cx| {
                    on_again(&id, window, cx);
                },
            ),
        )
}

fn row(one: &Message, theme: &Theme, presses: &Presses) -> AnyElement {
    let on_row = Rc::clone(&presses.row);
    let on_again = Rc::clone(&presses.again);
    let muted = paint(theme, Some(Token::InkMuted));
    let (id, open, turn) = (one.id.clone(), one.open, one.turn);
    let name = format!("inbox-row-{id}");
    let head = div()
        .id(gpui::SharedString::from(name.clone()))
        .debug_selector(move || name)
        .flex()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S4)))
        .child(
            Icon::new(one.icon)
                .with_size(px(f32::from(size::PRIORITY_ICON)))
                .text_color(paint(theme, Some(one.ink))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_color(paint(theme, Some(Token::InkBright)))
                        .child(one.summary.clone()),
                )
                .child(
                    div()
                        .text_color(paint(theme, Some(one.line_ink)))
                        .child(one.line.clone()),
                ),
        );
    let head = head
        .clickable(theme)
        .on_press(INBOX_PANEL_ROW, move |_, window, cx| {
            on_row(&id, open, turn, window, cx);
        });
    let detail = open.then(|| {
        div()
            .pl(px(
                f32::from(space::S12).mul_add(2.0, f32::from(size::PRIORITY_ICON))
            ))
            .pr(px(f32::from(space::S12)))
            .pb(px(f32::from(space::S8)))
            .text_color(muted)
            .children(one.detail.iter().map(|line| div().child(line.clone())))
            .children(one.again.then(|| again(&one.id, theme, on_again)))
    });

    div().child(head).children(detail).into_any_element()
}

type OnWatch = Box<dyn Fn(&mut Window, &mut App)>;

/// `entry` is the More menu's watch row, so the button says and refuses what the menu does.
pub(crate) struct Foot {
    pub(crate) line: WatchLine,
    pub(crate) entry: Option<MoreRow>,
    pub(crate) on_press: OnWatch,
}

fn foot(watch: Foot, theme: &Theme) -> Div {
    let Foot {
        line,
        entry,
        on_press,
    } = watch;
    let muted = paint(theme, Some(Token::InkMuted));
    let entry = entry.filter(|_| line.acts);
    let reason = entry
        .as_ref()
        .and_then(|row| row.note.clone().or_else(|| row.reason.clone()));
    let button = entry.map(move |row| {
        div()
            .debug_selector(|| "inbox-panel-watch".to_owned())
            .flex_none()
            .child(
                Button::new("inbox-panel-watch", row.label, theme)
                    .disabled(row.reason.is_some())
                    .on_press(INBOX_PANEL_WATCH, move |_, window, cx| on_press(window, cx)),
            )
    });

    div()
        .flex_none()
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S8)))
        .border_t_1()
        .border_color(paint(theme, Some(Token::Line)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(f32::from(space::S8)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(paint(theme, Some(line.ink)))
                        .child(line.words),
                )
                .children(button),
        )
        .children(reason.map(|why| div().text_color(muted).child(why)))
}

pub(crate) fn view(
    panel: &Panel,
    watch: Foot,
    theme: &Theme,
    presses: &Presses,
    on_hide: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let muted = paint(theme, Some(Token::InkMuted));
    let header = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S4)))
        .border_b_1()
        .border_color(paint(theme, Some(Token::Line)))
        .child(StateGlyph::new(
            Kind::Inbox.glyph(),
            paint(theme, Some(Token::InkBright)),
        ))
        .child(
            div()
                .text_color(paint(theme, Some(Token::InkBright)))
                .child("Inbox"),
        )
        .child(div().flex_1().text_color(muted).child(panel.head.clone()))
        .child(
            div()
                .debug_selector(|| "inbox-panel-hide".to_owned())
                .child(
                    IconButton::new("inbox-panel-hide", Lucide::Close, "Hide", theme)
                        .on_press(INBOX_PANEL_HIDE, move |_, window, cx| on_hide(window, cx)),
                ),
        );
    let content: Vec<AnyElement> = match &panel.body {
        Body::Said(words) => vec![
            div()
                .px(px(f32::from(space::S12)))
                .py(px(f32::from(space::S8)))
                .text_color(muted)
                .child(*words)
                .into_any_element(),
        ],
        Body::Listed(runs) => runs
            .iter()
            .flat_map(|(title, rows)| {
                let title: Div = div()
                    .px(px(f32::from(space::S12)))
                    .pt(px(f32::from(space::S8)))
                    .pb(px(f32::from(space::S4)))
                    .text_color(muted)
                    .child(*title);

                std::iter::once(title.into_any_element())
                    .chain(rows.iter().map(|one| row(one, theme, presses)))
            })
            .collect(),
    };

    div()
        .debug_selector(|| "inbox-panel".to_owned())
        .size_full()
        .flex()
        .flex_col()
        .typeset(text::CAPTION)
        .child(header)
        .child(
            div()
                .id("inbox-panel-rows")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .py(px(f32::from(space::S4)))
                .children(content),
        )
        .child(foot(watch, theme))
        .into_any_element()
}
