//! The workspace list as GPUI elements: one row per card, the selected one marked.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, App, InteractiveElement as _, StatefulInteractiveElement as _, Window};
use gpui::{IntoElement, ParentElement as _, SharedString, Styled as _, div, px, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Activity, Card, Ci, Claim, Row, Theme, Token, Workspaces};

use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::overlays::tooltip::Tooltip;
use crate::sidebar::{Badge, badges, block_name};
use crate::state_plate::PlateState;

type Toggle = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type Hover = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;

/// What the pointer does in the list.
#[derive(Clone)]
pub(crate) struct Pointer {
    /// A head was clicked: its block opens or folds.
    pub(crate) toggle: Toggle,
    /// The pointer came onto a card (`true`) or left it.
    pub(crate) hover: Hover,
}

/// A block's head: its name, then how many cards it has while open, or a badge per state while folded.
pub(crate) struct Head<'a> {
    pub(crate) block: &'a str,
    pub(crate) open: bool,
    pub(crate) count: usize,
    pub(crate) selected: bool,
    pub(crate) badges: Vec<Badge>,
}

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

fn ink(theme: &Theme, token: Token) -> gpui::Rgba {
    rgb(theme.color(token).hex())
}

fn badge(block: &str, badge: &Badge, theme: &Theme) -> impl IntoElement {
    let plate = PlateState::of(badge.group);
    let label = format!("{}: {}", badge.group.label(), badge.names.join(", "));
    let face = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .h(px(f32::from(size::BADGE)))
        .px(px(f32::from(space::S4)))
        .border_1()
        .border_color(ink(theme, Token::Line))
        .child(
            Icon::new(plate.icon())
                .with_size(px(f32::from(size::ICON)))
                .text_color(ink(theme, plate.ink())),
        )
        .child(
            div()
                .typeset(text::CAPTION)
                .text_color(ink(theme, Token::InkBright))
                .child(badge.names.len().to_string()),
        );
    let id = SharedString::from(format!("badge-{block}-{}", badge.group.key()));

    Tooltip::new(id, label, face, theme)
}

/// The head of one block, without its click.
pub(crate) fn head(head: &Head<'_>, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let chevron = if head.open {
        Lucide::ChevronDown
    } else {
        Lucide::ChevronRight
    };
    let background = if head.selected {
        Token::Selected
    } else {
        Token::Deck
    };
    let hull = ink(theme, Token::Hull);
    let tail = if head.open {
        div()
            .text_color(ink(theme, Token::InkMuted))
            .child(head.count.to_string())
    } else {
        div()
            .flex()
            .flex_wrap()
            .justify_end()
            .min_w_0()
            .gap(px(f32::from(space::S4)))
            .children(head.badges.iter().map(|one| badge(head.block, one, theme)))
    };

    div()
        .id(SharedString::from(format!("block-{}", head.block)))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .min_h(px(f32::from(size::BLOCK_HEAD)))
        .px(px(ROW_PAD_X))
        .py(px(f32::from(space::S4)))
        .rounded(px(f32::from(radius::PANE)))
        .bg(ink(theme, background))
        .when(!head.selected, |row| row.hover(move |style| style.bg(hull)))
        .child(
            Icon::new(chevron)
                .with_size(px(f32::from(size::ICON)))
                .text_color(ink(theme, Token::InkMuted)),
        )
        .child(
            div()
                .flex_none()
                .typeset(text::LABEL_STRONG)
                .text_color(ink(theme, Token::InkBright))
                .child(block_name(head.block)),
        )
        .child(div().flex_1().h(px(1.0)).bg(ink(theme, Token::Line)))
        .child(tail)
}

/// How far the window has got with the server's list of workspaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ListState {
    /// No list has been read yet.
    Loading,
    /// Why the list cannot be read.
    Failed(String),
    Ready,
}

/// What the window says in place of, or above, the cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shown<'a> {
    Loading,
    Failed(&'a str),
    NoWorkspaces,
}

/// What to say for `state`, `empty` while the list holds no card; none when the cards speak for themselves.
pub(crate) const fn shown(state: &ListState, empty: bool) -> Option<Shown<'_>> {
    match state {
        ListState::Failed(error) => Some(Shown::Failed(error.as_str())),
        ListState::Loading if empty => Some(Shown::Loading),
        ListState::Ready if empty => Some(Shown::NoWorkspaces),
        ListState::Loading | ListState::Ready => None,
    }
}

/// A scrolling column of the blocks of `workspaces` and the cards of the open ones.
pub(crate) fn list(workspaces: &Workspaces, theme: &Theme, pointer: &Pointer) -> impl IntoElement {
    let rows: Vec<AnyElement> = workspaces
        .rows()
        .into_iter()
        .map(|line| match line {
            Row::Head {
                block,
                open,
                count,
                selected,
            } => {
                let shown = Head {
                    block,
                    open,
                    count,
                    selected,
                    badges: badges(workspaces.cards(), block),
                };
                let toggle = Rc::clone(&pointer.toggle);
                let name = block.to_owned();

                head(&shown, theme)
                    .on_click(move |_, window, cx| toggle(&name, window, cx))
                    .into_any_element()
            }
            Row::Card { card, selected } => {
                let look = Look {
                    selected,
                    expanded: workspaces.is_expanded(&card.ws),
                };
                let hover = Rc::clone(&pointer.hover);
                let name = card.ws.clone();

                div()
                    .id(SharedString::from(format!("card-{}", card.ws)))
                    .on_hover(move |over, window, cx| hover(&name, *over, window, cx))
                    .child(row(card, look, theme))
                    .into_any_element()
            }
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

    use super::{ListState, Shown, activity_token, shown};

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
    fn loading_an_error_and_an_empty_list_are_told_apart() {
        let down = ListState::Failed("down".to_owned());
        let cases = [
            (&ListState::Loading, true, Some(Shown::Loading)),
            (&ListState::Loading, false, None),
            (&down, true, Some(Shown::Failed("down"))),
            (&down, false, Some(Shown::Failed("down"))),
            (&ListState::Ready, true, Some(Shown::NoWorkspaces)),
            (&ListState::Ready, false, None),
        ];

        for (state, empty, expected) in cases {
            assert_eq!(shown(state, empty), expected, "{state:?} empty={empty}");
        }
    }
}
