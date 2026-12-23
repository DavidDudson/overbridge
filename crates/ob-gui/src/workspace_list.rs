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
        Activity::Busy => Token::StatusRunning,
        Activity::Waiting => Token::StatusAttention,
        Activity::Done => Token::StatusDone,
        Activity::Idle => Token::Line,
        Activity::Away => Token::InkMuted,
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

/// One line per claim, then the flags: the card in full.
fn detail(card: &Card) -> Vec<String> {
    let mut lines: Vec<String> = card.claims.iter().map(claim_text).collect();
    if card.iceboxed {
        lines.push("iceboxed".to_owned());
    }
    if card.blocked {
        lines.push("blocked".to_owned());
    }
    lines
}

/// How a row is shown.
#[derive(Clone, Copy)]
struct Look {
    selected: bool,
    expanded: bool,
}

fn row(card: &Card, look: Look, theme: &Theme) -> impl IntoElement {
    let background = if look.selected {
        Token::Selected
    } else {
        Token::Deck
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
                .flex()
                .flex_col()
                .text_color(rgb(theme.color(Token::InkMuted).hex()))
                .children(if look.expanded {
                    detail(card)
                } else {
                    vec![summary(card)]
                }),
        )
}

/// The heading above the first card of a group.
fn header(text: String, theme: &Theme) -> impl IntoElement {
    div()
        .px(px(ROW_PAD_X))
        .py(px(ROW_PAD_Y))
        .text_color(rgb(theme.color(Token::InkMuted).hex()))
        .child(text)
}

/// The line that explains an empty or unreachable list: the server's error, else "no workspaces" while there are none.
pub(crate) fn status(error: Option<&str>, empty: bool) -> Option<String> {
    match (error, empty) {
        (Some(error), _) => Some(error.to_owned()),
        (None, true) => Some("no workspaces".to_owned()),
        (None, false) => None,
    }
}

/// A scrolling column of the cards of `workspaces`.
pub(crate) fn list(workspaces: &Workspaces, theme: &Theme) -> impl IntoElement {
    let marked = workspaces.selected().map(|card| card.ws.as_str());
    let heads = crate::sidebar::group_headers(workspaces.cards());
    let rows: Vec<_> = workspaces
        .cards()
        .iter()
        .zip(heads)
        .map(|(card, head)| {
            let look = Look {
                selected: marked == Some(card.ws.as_str()),
                expanded: workspaces.is_expanded(&card.ws),
            };
            div()
                .flex()
                .flex_col()
                .children(head.map(|text| header(text, theme)))
                .child(row(card, look, theme))
        })
        .collect();
    div()
        .id("workspaces")
        .flex()
        .flex_col()
        .size_full()
        .overflow_y_scroll()
        .children(rows)
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{Activity, Theme};

    use super::{activity_token, status};

    #[test]
    fn every_activity_has_its_own_dot_colour() {
        let theme = Theme::darcula();
        let colours: std::collections::BTreeSet<u32> = [
            Activity::Busy,
            Activity::Waiting,
            Activity::Done,
            Activity::Idle,
            Activity::Away,
        ]
        .map(|activity| theme.color(activity_token(activity)).hex())
        .into();

        assert_eq!(colours.len(), 5);
    }

    #[test]
    fn an_error_or_an_empty_list_is_explained() {
        assert_eq!(status(Some("down"), false).as_deref(), Some("down"));
        assert_eq!(status(Some("down"), true).as_deref(), Some("down"));
        assert_eq!(status(None, true).as_deref(), Some("no workspaces"));
        assert_eq!(status(None, false), None);
    }
}
