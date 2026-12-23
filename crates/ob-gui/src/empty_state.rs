//! What the window shows while there is no workspace to show: loading, or how to start one.

use gpui::{Div, IntoElement, ParentElement as _, Styled as _, div, px, rgb};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Action, Theme, Token};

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

/// How to start a workspace and find the work list, above `open`, the button that shows the list.
pub(crate) fn no_workspaces(theme: &Theme, open: impl IntoElement) -> Div {
    let start = format!(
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
        .child(start)
        .child(find)
        .child(open);

    centred("No workspaces yet", theme, body)
}
