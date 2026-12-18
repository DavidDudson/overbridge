//! The workspace list as GPUI elements: one row per card, the selected one marked.

use gpui::{InteractiveElement as _, StatefulInteractiveElement as _};
use gpui::{IntoElement, ParentElement as _, Styled as _, div, px, rgb};
use ob_gui_api::{Activity, Card, Ci, Claim, Theme, Token, Workspaces};

const ROW_GAP: f32 = 8.0;
const ROW_PAD_X: f32 = 10.0;
const ROW_PAD_Y: f32 = 4.0;
const DOT: f32 = 8.0;

const fn activity_token(activity: Activity) -> Token {
    match activity {
        Activity::Busy => Token::Info,
        Activity::Waiting => Token::Warning,
        Activity::Done => Token::Success,
        Activity::Idle => Token::Muted,
        Activity::Away => Token::MutedForeground,
    }
}

fn claim_text(claim: &Claim) -> String {
    let mut text = claim.repo.clone();
    if let Some(branch) = &claim.branch {
        text.push(' ');
        text.push_str(branch);
    }
    if let Some(number) = claim.pr {
        text.push_str(" #");
        text.push_str(&number.to_string());
    }
    match claim.ci {
        Some(Ci::Passing) => text.push_str(" ok"),
        Some(Ci::Failing) => text.push_str(" failing"),
        Some(Ci::Pending) => text.push_str(" pending"),
        None => {}
    }
    text
}

fn summary(card: &Card) -> String {
    let mut parts: Vec<String> = card.claims.iter().map(claim_text).collect();
    if card.iceboxed {
        parts.push("iceboxed".to_owned());
    }
    if card.blocked {
        parts.push("blocked".to_owned());
    }
    parts.join("  ")
}

fn row(card: &Card, selected: bool, theme: &Theme) -> impl IntoElement {
    let background = if selected {
        Token::Selection
    } else {
        Token::Background
    };
    div()
        .flex()
        .items_center()
        .gap(px(ROW_GAP))
        .px(px(ROW_PAD_X))
        .py(px(ROW_PAD_Y))
        .bg(rgb(theme.color(background).hex()))
        .child(
            div()
                .size(px(DOT))
                .rounded_full()
                .bg(rgb(theme.color(activity_token(card.activity)).hex())),
        )
        .child(card.ws.clone())
        .child(
            div()
                .text_color(rgb(theme.color(Token::MutedForeground).hex()))
                .child(summary(card)),
        )
}

/// A scrolling column of the cards of `workspaces`.
pub(crate) fn list(workspaces: &Workspaces, theme: &Theme) -> impl IntoElement {
    let marked = workspaces.selected().map(|card| card.ws.as_str());
    let rows: Vec<_> = workspaces
        .cards()
        .iter()
        .map(|card| row(card, marked == Some(card.ws.as_str()), theme))
        .collect();
    div()
        .id("workspaces")
        .flex()
        .flex_col()
        .size_full()
        .overflow_y_scroll()
        .children(rows)
}
