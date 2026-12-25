//! The workspace list as GPUI elements: a head per block and a card per workspace.

use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, ScrollHandle, StatefulInteractiveElement as _,
    Window, anchored, deferred, relative,
};
use gpui::{IntoElement, ParentElement as _, SharedString, Styled as _, div, px, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Action, Card, Row, Theme, Token, Workspaces};
use ob_proto::gui::Restore;
use ob_state::Block;

use crate::card_menu::{choices, pull_request};
use crate::controls::ringed_field;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::overlays::context_menu::{ContextMenu, Entry, Item};
use crate::overlays::hover_card::{HoverLook, hover_card};
use crate::overlays::tooltip::Tooltip;
use crate::sidebar::{Badge, badges, block_name};
use crate::state_plate::PlateState;
use crate::status_bar::Server;
use crate::workspace_card::{self, CardLook, Marks};

type Toggle = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type Hover = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;
type Choose = Rc<dyn Fn(&str, Action, &mut Window, &mut App)>;
type Listed = Rc<dyn Fn(&str, u64) -> bool>;

/// What the pointer does in the list.
#[derive(Clone)]
pub(crate) struct Pointer {
    /// A head was clicked: its block opens or folds.
    pub(crate) toggle: Toggle,
    /// The pointer came onto a card (`true`) or left it.
    pub(crate) hover: Hover,
    /// An entry of a card's context menu was chosen.
    pub(crate) choose: Choose,
    /// Whether the address of this repo's pull request is known.
    pub(crate) listed: Listed,
    pub(crate) server: Server,
}

fn menu(card: &Card, pointer: &Pointer) -> Vec<Entry> {
    let listed = pull_request(card).is_some_and(|(repo, number)| (pointer.listed)(repo, number));
    let mut entries = vec![Entry::Header(SharedString::from(card.ws.clone()))];

    for choice in choices(card, listed, pointer.server) {
        let choose = Rc::clone(&pointer.choose);
        let ws = card.ws.clone();
        let mut item = Item::new(choice.label)
            .key(choice.action.key())
            .on_click(move |window, cx| choose(&ws, choice.action, window, cx));
        if let Some(reason) = choice.reason {
            item = item.disabled(reason);
        }
        if choice.action == Action::Dismiss {
            entries.push(Entry::Separator);
            item = item.destructive();
        }
        entries.push(Entry::Item(item));
    }

    entries
}

/// A block's head: its name, then how many cards it has while open, or a badge per state while folded.
pub(crate) struct Head<'a> {
    pub(crate) block: &'a str,
    /// What the head says.
    pub(crate) name: String,
    pub(crate) open: bool,
    pub(crate) count: usize,
    /// The keyboard is on it.
    pub(crate) ringed: bool,
    pub(crate) badges: Vec<Badge>,
}

const ROW_PAD_X: f32 = 10.0;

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

/// The colour of a block's name; a decorator's group has none of its own.
fn head_ink(block: &str) -> Token {
    [
        (Block::NeedsYou, Token::StatusAttention),
        (Block::Active, Token::StatusRunning),
        (Block::Quiet, Token::InkMuted),
        (Block::Frozen, Token::InkMuted),
    ]
    .into_iter()
    .find(|(known, _)| known.label() == block)
    .map_or(Token::InkBright, |(_, token)| token)
}

/// The head of one block, without its click.
pub(crate) fn head(head: &Head<'_>, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let chevron = if head.open {
        Lucide::ChevronDown
    } else {
        Lucide::ChevronRight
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
        .bg(ink(theme, Token::Deck))
        .hover(move |style| style.bg(hull))
        .child(
            Icon::new(chevron)
                .with_size(px(f32::from(size::ICON)))
                .text_color(ink(theme, Token::InkMuted)),
        )
        .child(
            div()
                .flex_none()
                .typeset(text::LABEL_STRONG)
                .text_color(ink(theme, head_ink(head.block)))
                .child(head.name.clone()),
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
    /// The server is still attaching to the running agents.
    Restoring(&'a Restore),
}

/// What to say for `state`, `empty` while the list holds no card; none when the cards speak for themselves.
pub(crate) const fn shown<'a>(
    state: &'a ListState,
    empty: bool,
    restore: Option<&'a Restore>,
) -> Option<Shown<'a>> {
    match (state, restore) {
        (ListState::Failed(error), _) => Some(Shown::Failed(error.as_str())),
        (ListState::Ready, Some(restore)) => Some(Shown::Restoring(restore)),
        (ListState::Loading, _) if empty => Some(Shown::Loading),
        (ListState::Ready, None) if empty => Some(Shown::NoWorkspaces),
        (ListState::Loading | ListState::Ready, _) => None,
    }
}

/// `head` with its keyboard ring.
pub(crate) fn ring(head: impl IntoElement, ringed: bool, theme: &Theme) -> gpui::Div {
    ringed_field(head, ringed.then(|| ink(theme, Token::Focus).into()))
}

/// `floating` to the right of the card it is in, drawn over the rest of the window and kept inside it.
fn beside(floating: AnyElement) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .left(relative(1.0))
        .child(deferred(anchored().snap_to_window().child(floating)))
}

/// How the list is drawn.
pub(crate) struct View<'a> {
    /// The list has the keyboard, so its cursor is drawn.
    pub(crate) keyboard: bool,
    pub(crate) compact: bool,
    /// The heads are decorator groups, written as the decorator wrote them.
    pub(crate) grouped: bool,
    /// What differs from the default view, said above the cards.
    pub(crate) caption: Option<String>,
    /// The workspace whose hover card shows.
    pub(crate) peek: Option<&'a str>,
    pub(crate) scroll: &'a ScrollHandle,
}

/// A scrolling column of the blocks of `workspaces` and the cards of the open ones.
pub(crate) fn list(
    workspaces: &Workspaces,
    restore: Option<&Restore>,
    view: &View<'_>,
    theme: &Theme,
    pointer: &Pointer,
) -> impl IntoElement {
    let keyboard = view.keyboard;
    let caption = view.caption.clone().map(|text| {
        div()
            .flex_none()
            .px(px(ROW_PAD_X))
            .py(px(f32::from(space::S4)))
            .typeset(text::CAPTION)
            .text_color(ink(theme, Token::InkMuted))
            .child(text)
            .into_any_element()
    });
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
                    name: if view.grouped {
                        block.to_owned()
                    } else {
                        block_name(block)
                    },
                    open,
                    count,
                    ringed: selected && keyboard,
                    badges: badges(workspaces.shown(), block),
                };
                let toggle = Rc::clone(&pointer.toggle);
                let name = block.to_owned();

                let face =
                    head(&shown, theme).on_click(move |_, window, cx| toggle(&name, window, cx));

                ring(face, shown.ringed, theme)
                    .flex_none()
                    .into_any_element()
            }
            Row::Card { card, selected } => {
                let marks = Marks {
                    selected: workspaces.focused() == Some(card.ws.as_str()),
                    ringed: selected && keyboard,
                    compact: view.compact,
                };
                let look = if restore.is_some_and(|restore| restore.pending.contains(&card.ws)) {
                    CardLook::attaching(card)
                } else {
                    CardLook::of(card)
                };
                let hover = Rc::clone(&pointer.hover);
                let name = card.ws.clone();
                let shown = (view.peek == Some(card.ws.as_str()))
                    .then(|| beside(hover_card(HoverLook::of(card), theme)));

                let face = div()
                    .id(SharedString::from(format!("card-{}", card.ws)))
                    .relative()
                    .on_hover(move |over, window, cx| hover(&name, *over, window, cx))
                    .flex_none()
                    .child(workspace_card::card(&card.ws, look, marks, theme))
                    .children(shown);
                let id = SharedString::from(format!("card-menu-{}", card.ws));

                ContextMenu::new(id, face, menu(card, pointer), theme).into_any_element()
            }
        })
        .collect();

    div()
        .id("workspaces")
        .flex()
        .flex_col()
        .size_full()
        .overflow_y_scroll()
        .track_scroll(view.scroll)
        .children(caption)
        .children(rows)
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Token;
    use ob_proto::gui::Restore;

    use super::{ListState, Shown, head_ink, shown};

    #[test]
    fn a_block_name_takes_its_blocks_colour_and_a_decorator_group_none() {
        let cases = [
            ("needs you", Token::StatusAttention),
            ("active", Token::StatusRunning),
            ("quiet", Token::InkMuted),
            ("frozen", Token::InkMuted),
            ("web", Token::InkBright),
        ];

        for (block, ink) in cases {
            assert_eq!(head_ink(block), ink, "{block}");
        }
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
            assert_eq!(
                shown(state, empty, None),
                expected,
                "{state:?} empty={empty}"
            );
        }

        let restore = Restore::default();
        let restoring = [
            (&ListState::Ready, Some(Shown::Restoring(&restore))),
            (&ListState::Loading, None),
            (&down, Some(Shown::Failed("down"))),
        ];
        for (state, expected) in restoring {
            assert_eq!(shown(state, false, Some(&restore)), expected, "{state:?}");
        }
    }
}
