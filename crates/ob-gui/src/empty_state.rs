//! What the window shows while there is no workspace to show: loading, or how to start one.

use gpui::{AnyElement, Div, IntoElement, ParentElement as _, Styled as _, div, px, rgb};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Action, Theme, Token};
use ob_proto::gui::{Restore, WorkRow};

use crate::context_gauge::ContextGauge;
use crate::overlays::key_hint::KeyHint;

use crate::controller::OPEN_PALETTE;
use crate::fonts::Typeset as _;
use crate::tabs::Tab;

/// The muted line at the head of an empty list.
pub(crate) const LIST_HINT: &str = "Workspaces show up here, sorted by what needs you.";

fn ink(theme: &Theme, token: Token) -> gpui::Rgba {
    rgb(theme.color(token).hex())
}

/// A centred column under a title.
fn centred(title: &'static str, theme: &Theme, body: impl IntoElement) -> Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(f32::from(size::VACANT)))
                .flex()
                .flex_col()
                .gap(px(f32::from(space::S12)))
                .child(
                    div()
                        .typeset(text::TITLE)
                        .text_color(ink(theme, Token::InkBright))
                        .child(title),
                )
                .child(body),
        )
}

pub(crate) fn loading(theme: &Theme) -> Div {
    centred("Restoring your workspaces", theme, div())
}

/// An item's id as a line names it: a number takes its `#`.
pub(crate) fn item_name(id: &str) -> String {
    if id.chars().all(|letter| letter.is_ascii_digit()) {
        format!("#{id}")
    } else {
        id.to_owned()
    }
}

/// How many of the running agents the server has attached to, and which one it is on.
pub(crate) fn restoring(theme: &Theme, restore: &Restore) -> Div {
    let count = format!("{} / {}", restore.done, restore.total);
    let gauge = ContextGauge::new(theme, restore.done, restore.total, count).count(theme);
    let body = div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(f32::from(space::S12)))
        .child(gauge)
        .children(restore.current.as_ref().map(|ws| {
            div()
                .text_color(ink(theme, Token::InkMuted))
                .child(format!("Attaching to the agent in {ws}"))
        }))
        .child(
            div()
                .text_color(ink(theme, Token::InkMuted))
                .child("Their terminals open once every agent is attached."),
        );

    centred("Restoring your workspaces", theme, body)
}

/// The top items of the work list, each beside the number key that starts it.
fn suggestions(
    theme: &Theme,
    items: &[WorkRow],
    pressed: &dyn Fn(&WorkRow, Div) -> AnyElement,
) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S4)))
        .children(items.iter().zip(1_u8..).map(|(item, number)| {
            let row = div()
                .flex()
                .items_center()
                .gap(px(f32::from(space::S8)))
                .child(
                    div()
                        .flex_none()
                        .typeset(text::READOUT)
                        .text_color(ink(theme, Token::InkMuted))
                        .child(item_name(&item.id)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(ink(theme, Token::InkBright))
                        .child(item.title.replace(char::is_control, " ")),
                )
                .child(KeyHint::new(&number.to_string(), theme));

            pressed(item, row)
        }))
}

/// How to start a workspace and find the work list, above `open`, the button that shows the list.
pub(crate) fn no_workspaces(
    theme: &Theme,
    items: &[WorkRow],
    pressed: &dyn Fn(&WorkRow, Div) -> AnyElement,
    start: Option<AnyElement>,
    open: impl IntoElement,
) -> Div {
    let buttons = div()
        .flex()
        .gap(px(f32::from(space::S8)))
        .children(start)
        .child(open);
    if !items.is_empty() {
        let body = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(f32::from(space::S12)))
            .text_color(ink(theme, Token::Ink))
            .child(
                "Pick an issue to start an agent in its own worktree. \
                 These are at the top of your work list.",
            )
            .child(suggestions(theme, items, pressed))
            .child(buttons);

        return centred("No workspaces yet", theme, body);
    }
    let press = format!(
        "Press {} and type a repo and an issue number to start an agent in its own worktree.",
        Action::New.key()
    );
    let find = format!(
        "To pick an issue first, open your work list: {OPEN_PALETTE}, then Tab: {}.",
        Tab::Work.name()
    );
    let body = div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(f32::from(space::S12)))
        .text_color(ink(theme, Token::Ink))
        .child(press)
        .child(find)
        .child(buttons);

    centred("No workspaces yet", theme, body)
}
