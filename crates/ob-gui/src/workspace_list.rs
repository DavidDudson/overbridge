use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, ScrollHandle, StatefulInteractiveElement as _,
    Window, anchored, deferred, relative,
};
use gpui::{IntoElement, ParentElement as _, SharedString, Styled as _, div, px, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::{
    ARMADA_DISBAND, ARMADA_HEAD, ARMADA_PAUSE, ARMADA_REMOVE, ARMADA_RESUME, WORKSPACE_GROUP_FOLD,
    WORKSPACE_OPEN,
};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Action, ArmadaHead, Card, Row, StateLook, Theme, Token, Workspaces};
use ob_proto::gui::Restore;
use ob_state::{Group, REVIEWS};

use crate::actions;
use crate::armada_view;
use crate::armadas::{self, Ending};
use crate::card_menu::{choices, pull_request, silence};
use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::controls::ringed_field;
use crate::count_badge::count_badge;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::overlays::context_menu::{ContextMenu, Entry, Item};
use crate::overlays::hover_card::{HoverLook, hover_card};
use crate::overlays::tooltip::Tooltip;
use crate::sidebar::{Badge, badges, block_name, head_look};
use crate::state_glyph::StateGlyph;
use crate::state_plate::PlateState;
use crate::status_bar::Server;
use crate::workspace_card::{self, CardLook, Marks};

type Toggle = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub(crate) type Hover = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;
type Choose = Rc<dyn Fn(&str, Action, &mut Window, &mut App)>;
type PauseArmada = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;
type EndArmada = Rc<dyn Fn(&str, Ending, &mut Window, &mut App)>;

/// What an armada's menu does.
#[derive(Clone)]
pub(crate) struct ArmadaHands {
    /// `true` pauses the armada, `false` resumes it.
    pub(crate) pause: PauseArmada,
    /// Asks before it ends the armada.
    pub(crate) end: EndArmada,
    pub(crate) server: Server,
}
type Listed = Rc<dyn Fn(&str, u64) -> bool>;
type Open = Rc<dyn Fn(&str, &mut Window, &mut App)>;

#[derive(Clone)]
pub(crate) struct Pointer {
    pub(crate) toggle: Toggle,
    pub(crate) toggle_armada: Toggle,
    pub(crate) open: Open,
    /// `true` when the pointer came onto a card, `false` when it left.
    pub(crate) hover: Hover,
    pub(crate) choose: Choose,
    /// Silences the PR of a review workspace.
    pub(crate) silence: Open,
    pub(crate) armada: ArmadaHands,
    pub(crate) listed: Listed,
    pub(crate) server: Server,
}

pub(crate) fn menu(card: &Card, pointer: &Pointer) -> Vec<Entry> {
    let listed = pull_request(card).is_some_and(|(repo, number)| (pointer.listed)(repo, number));
    let mut entries = vec![Entry::Header(SharedString::from(card.ws.clone()))];

    for choice in choices(card, listed, pointer.server) {
        let choose = Rc::clone(&pointer.choose);
        let ws = card.ws.clone();
        let mut item = Item::new(choice.label).on_press(choice.control, move |window, cx| {
            choose(&ws, choice.action, window, cx);
        });
        if let Some(reason) = choice.reason {
            item = item.disabled(reason);
        }
        if choice.action == Action::Dismiss {
            if let Some(entry) = silence(card, listed, pointer.server) {
                let silence = Rc::clone(&pointer.silence);
                let ws = card.ws.clone();
                let item = Item::new(entry.label)
                    .on_press(entry.control, move |window, cx| silence(&ws, window, cx));
                entries.push(Entry::Item(match entry.reason {
                    Some(reason) => item.disabled(reason),
                    None => item,
                }));
            }
            entries.push(Entry::Separator);
            item = item.destructive();
        }
        entries.push(Entry::Item(item));
    }

    entries
}

pub(crate) fn armada_menu(head: &ArmadaHead, hands: &ArmadaHands) -> Vec<Entry> {
    let mut entries = vec![Entry::Header(SharedString::from(head.name.clone()))];
    let reachable = |item: Item| {
        if hands.server == Server::Disconnected {
            item.disabled(actions::DOWN)
        } else {
            item
        }
    };

    if let Some((label, pause)) = armadas::pause_entry(head) {
        let choose = Rc::clone(&hands.pause);
        let name = head.name.clone();
        let item = Item::new(label).on_press(
            if pause { ARMADA_PAUSE } else { ARMADA_RESUME },
            move |window, cx| choose(&name, pause, window, cx),
        );
        entries.push(Entry::Item(reachable(item)));
        entries.push(Entry::Separator);
    }

    for (label, control, ending) in [
        ("Disband\u{2026}", ARMADA_DISBAND, Ending::Disband),
        ("Remove\u{2026}", ARMADA_REMOVE, Ending::Remove),
    ] {
        let choose = Rc::clone(&hands.end);
        let name = head.name.clone();
        let item = Item::new(label).on_press(control, move |window, cx| {
            choose(&name, ending, window, cx);
        });
        let item = match ending {
            Ending::Disband => item,
            Ending::Remove => item.destructive(),
        };
        entries.push(Entry::Item(reachable(item)));
    }

    entries
}

/// Shows the card count while open, or a badge per state while folded.
pub(crate) struct Head<'a> {
    pub(crate) block: &'a str,
    pub(crate) name: String,
    pub(crate) open: bool,
    pub(crate) count: usize,
    pub(crate) ringed: bool,
    pub(crate) badges: Vec<Badge>,
    /// The configured colour of a state head's name.
    pub(crate) ink: Option<Token>,
    /// Ahead of the name, on a section that is not a workspace state.
    pub(crate) icon: Option<PlateState>,
}

const ROW_PAD_X: f32 = 12.0;

fn ink(theme: &Theme, token: Token) -> gpui::Rgba {
    rgb(theme.color(token).hex())
}

fn badge(block: &str, badge: &Badge, theme: &Theme) -> impl IntoElement {
    let plate = PlateState::of(badge.group);
    let label = format!("{}: {}", badge.label(), badge.names.join(", "));
    let face = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .h(px(f32::from(size::BADGE)))
        .px(px(f32::from(space::S4)))
        .child(StateGlyph::new(plate.glyph(), ink(theme, badge.ink())))
        .child(count_badge(badge.names.len()).text_color(ink(theme, Token::InkBright)));
    let id = SharedString::from(format!("badge-{block}-{}", badge.group.key()));

    Tooltip::new(id, label, face, theme)
}

/// The colour of a section's name, as the TUI colours it; a decorator's group has none of its own.
fn head_ink(section: &str) -> Token {
    if section == REVIEWS {
        return Token::InkMuted;
    }

    Group::ALL
        .into_iter()
        .find(|group| group.label() == section)
        .map_or(Token::InkBright, |group| match group {
            Group::Stuck | Group::CiFailing | Group::Conflict => Token::StatusFailed,
            Group::BurningTokens => Token::StatusRunning,
            Group::WaitingOnChecks
            | Group::WaitingOnCi
            | Group::WaitingOnOthers
            | Group::Idle
            | Group::Done
            | Group::Paused
            | Group::LocalReview
            | Group::Iceboxed => Token::InkMuted,
            Group::CommentProposals
            | Group::WaitingForInput
            | Group::PlanToApprove
            | Group::Requests
            | Group::ReviewReady
            | Group::ChangesRequested => Token::StatusAttention,
        })
}

/// Without its click.
pub(crate) fn head(head: &Head<'_>, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let chevron = if head.open {
        Lucide::ChevronDown
    } else {
        Lucide::ChevronRight
    };
    // a folded head with no badge to stand for its cards still counts them
    let tail = if head.open || head.badges.is_empty() {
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
        .clickable(theme)
        .child(
            Icon::new(chevron)
                .with_size(px(f32::from(size::ICON)))
                .text_color(ink(theme, Token::InkMuted)),
        )
        .children(
            head.icon
                .map(|plate| StateGlyph::new(plate.glyph(), ink(theme, plate.ink()))),
        )
        .child(
            div()
                .flex_none()
                .typeset(text::LABEL_STRONG)
                .text_color(ink(theme, head.ink.unwrap_or_else(|| head_ink(head.block))))
                .child(head.name.clone()),
        )
        .child(div().flex_1().h(px(1.0)).bg(ink(theme, Token::Line)))
        .child(tail)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ListState {
    Loading,
    Failed(String),
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shown<'a> {
    Loading,
    Failed(&'a str),
    NoWorkspaces,
    Restoring(&'a Restore),
}

/// `empty`: the list holds no card. None when the cards speak for themselves.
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

pub(crate) fn ring(head: impl IntoElement, ringed: bool, theme: &Theme) -> gpui::Div {
    ringed_field(head, ringed.then(|| ink(theme, Token::Focus).into()))
}

/// To the right of its card, drawn over the rest of the window and kept inside it.
fn beside(floating: AnyElement) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .left(relative(1.0))
        .child(deferred(anchored().snap_to_window().child(floating)))
}

pub(crate) struct View<'a> {
    /// The cursor is drawn only then.
    pub(crate) keyboard: bool,
    pub(crate) compact: bool,
    /// Written as the decorator wrote them.
    pub(crate) grouped: bool,
    /// How the view differs from the default.
    pub(crate) caption: Option<String>,
    pub(crate) peek: Option<&'a str>,
    pub(crate) scroll: &'a ScrollHandle,
    /// Workspaces whose removal this window asked for.
    pub(crate) leaving: &'a HashMap<String, Option<String>>,
}

fn caption_line(text: String, theme: &Theme) -> AnyElement {
    div()
        .flex_none()
        .px(px(ROW_PAD_X))
        .py(px(f32::from(space::S4)))
        .typeset(text::CAPTION)
        .text_color(ink(theme, Token::InkMuted))
        .child(text)
        .into_any_element()
}

pub(crate) fn list(
    workspaces: &Workspaces,
    restore: Option<&Restore>,
    view: &View<'_>,
    theme: &Theme,
    pointer: &Pointer,
) -> impl IntoElement {
    let keyboard = view.keyboard;
    let caption = view.caption.clone().map(|text| caption_line(text, theme));
    let rows: Vec<AnyElement> = workspaces
        .rows()
        .into_iter()
        .map(|line| match line {
            Row::Label(text) => armada_view::label(text, theme).into_any_element(),
            Row::Armada {
                head,
                open,
                selected,
            } => {
                let needs_you = armadas::needs_you(head, workspaces.cards());
                let toggle = Rc::clone(&pointer.toggle_armada);
                let name = head.name.clone();
                let face = armada_view::head(head, open, needs_you, theme)
                    .on_press(ARMADA_HEAD, move |_, window, cx| toggle(&name, window, cx));

                let row = ring(face, selected && keyboard, theme).flex_none();
                let id = SharedString::from(format!("armada-menu-{}", head.name));

                ContextMenu::new(id, row, armada_menu(head, &pointer.armada), theme)
                    .into_any_element()
            }
            Row::Head {
                block,
                open,
                count,
                selected,
            } => {
                let look = if view.grouped {
                    StateLook::default()
                } else {
                    head_look(workspaces.shown(), block)
                };
                let shown = Head {
                    block,
                    ink: look.ink,
                    name: match look.label {
                        _ if view.grouped => block.to_owned(),
                        Some(label) => label,
                        None => block_name(block),
                    },
                    open,
                    count,
                    ringed: selected && keyboard,
                    icon: None,
                    badges: badges(
                        workspaces
                            .shown()
                            .filter(|card| !workspaces.in_armada(card)),
                        block,
                    ),
                };
                let toggle = Rc::clone(&pointer.toggle);
                let name = block.to_owned();

                let face =
                    head(&shown, theme).on_press(WORKSPACE_GROUP_FOLD, move |_, window, cx| {
                        toggle(&name, window, cx);
                    });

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
                let look = if view.leaving.contains_key(&card.ws) {
                    CardLook::removing(card)
                } else if restore.is_some_and(|restore| restore.pending.contains(&card.ws)) {
                    CardLook::attaching(card)
                } else {
                    workspaces
                        .stall_of(&card.ws)
                        .map_or_else(|| CardLook::of(card), |why| CardLook::stalled(card, why))
                };
                let look = if workspaces.is_focus_item(&card.ws) {
                    look.focused()
                } else {
                    look
                };
                let look = look.searched(card, workspaces.query(), marks.compact);
                let peeked = view.peek == Some(card.ws.as_str());
                let row = card_row(card, (look, marks), peeked, theme, pointer);

                nested(row, workspaces.in_armada(card))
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

pub(crate) fn card_row(
    card: &Card,
    (look, marks): (CardLook, Marks),
    peeked: bool,
    theme: &Theme,
    pointer: &Pointer,
) -> impl IntoElement {
    let hover = Rc::clone(&pointer.hover);
    let name = card.ws.clone();
    let open = Rc::clone(&pointer.open);
    let opened = card.ws.clone();
    let shown = peeked.then(|| beside(hover_card(HoverLook::of(card), theme)));

    let face = div()
        .id(SharedString::from(format!("card-{}", card.ws)))
        .debug_selector({
            let ws = card.ws.clone();
            move || format!("card-{ws}")
        })
        .relative()
        .on_hover(move |over, window, cx| hover(&name, *over, window, cx))
        .on_press(WORKSPACE_OPEN, move |_, window, cx| {
            open(&opened, window, cx);
        })
        .flex_none()
        .child(workspace_card::card(&card.ws, look, marks, theme))
        .children(shown);
    let id = SharedString::from(format!("card-menu-{}", card.ws));

    ContextMenu::new(id, face, menu(card, pointer), theme)
}

/// A workspace under its armada's head sits indented.
fn nested(row: impl IntoElement, under_a_head: bool) -> AnyElement {
    if under_a_head {
        div()
            .flex_none()
            .pl(px(f32::from(space::S12)))
            .child(row)
            .into_any_element()
    } else {
        row.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Token;
    use ob_proto::gui::Restore;

    use super::{ListState, Shown, head_ink, shown};

    #[test]
    fn a_section_name_takes_the_tuis_colour_and_a_decorator_group_none() {
        let cases = [
            ("Needs input", Token::StatusAttention),
            ("CI failing", Token::StatusFailed),
            ("Working", Token::StatusRunning),
            ("Waiting on checks", Token::InkMuted),
            ("Iceboxed", Token::InkMuted),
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
