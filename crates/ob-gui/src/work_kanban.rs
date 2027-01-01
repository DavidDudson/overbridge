//! Draws Work's Kanban view: a column per tracker status, a card per ticket with its menu.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::control_ids::{WORK_CARD, WORK_CARD_OPEN, WORK_CARD_SILENCE, WORK_CARD_START};
use ob_gui_api::metrics::{radius, size, space};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{KanbanBoard, KanbanCard, Span};

use crate::actions::DOWN;
use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::lines_view;
use crate::overlays::context_menu::{ContextMenu, Entry, Item};
use crate::status_bar::Server;

#[derive(Debug, Clone, Copy)]
pub(crate) enum CardAct {
    Select,
    Open,
    Start,
    Silence,
}

pub(crate) type OnCard = Rc<dyn Fn(&str, CardAct, &mut Window, &mut App)>;

#[derive(PartialEq, Eq)]
struct Spot {
    key: String,
    state: Option<String>,
    across: usize,
    depth: usize,
}

/// Where the board and each of its columns are scrolled to.
#[derive(Default)]
pub(crate) struct KanbanScroll {
    across: ScrollHandle,
    columns: BTreeMap<Option<String>, ScrollHandle>,
    /// The selected card and where it was when last scrolled to, so the user's own
    /// scrolling is left alone.
    revealed: Option<Spot>,
}

impl KanbanScroll {
    pub(crate) fn follow(&mut self, board: &KanbanBoard) {
        for column in &board.columns {
            self.columns.entry(column.state.clone()).or_default();
        }

        let selected = board.columns.iter().enumerate().find_map(|(at, column)| {
            let depth = column.cards.iter().position(|card| card.selected)?;
            let card = column.cards.get(depth)?;

            Some(Spot {
                key: card.key.clone(),
                state: column.state.clone(),
                across: at,
                depth,
            })
        });
        let Some(spot) = selected else {
            return;
        };
        if self.revealed.as_ref() != Some(&spot) {
            self.across.scroll_to_item(spot.across);
            if let Some(column) = self.columns.get(&spot.state) {
                column.scroll_to_item(spot.depth);
            }
            self.revealed = Some(spot);
        }
    }
}

fn menu(card: &KanbanCard, server: Server, on: &OnCard) -> Vec<Entry> {
    let silence = if card.silenced {
        "Unsilence"
    } else {
        "Silence"
    };
    let entry = |label: &'static str, control, act, refused: Option<&'static str>| {
        let on = Rc::clone(on);
        let key = card.key.clone();
        let item = Item::new(label).on_press(control, move |window, cx| on(&key, act, window, cx));

        Entry::Item(match refused {
            Some(reason) => item.disabled(reason),
            None => item,
        })
    };
    let down = (server == Server::Disconnected).then_some(DOWN);
    let unlinked = (!card.linked).then_some("This ticket has no link.");

    vec![
        Entry::Header(SharedString::from(card.id.clone())),
        entry("Open", WORK_CARD_OPEN, CardAct::Open, unlinked),
        entry("Start", WORK_CARD_START, CardAct::Start, down),
        entry(
            silence,
            WORK_CARD_SILENCE,
            CardAct::Silence,
            down.or(unlinked),
        ),
    ]
}

fn words(span: &Span, theme: &Theme) -> AnyElement {
    div()
        .text_color(rgb(theme.color(span.token).hex()))
        .child(span.text.clone())
        .into_any_element()
}

fn card(card: &KanbanCard, theme: &Theme, server: Server, on: &OnCard) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let (background, border) = if card.selected {
        (Token::Selected, Token::Focus)
    } else {
        (Token::Deck, Token::Line)
    };
    let named = card.id.starts_with(&card.repo);
    let select = Rc::clone(on);
    let key = card.key.clone();
    let face = div()
        .id(SharedString::from(format!("work-card:{key}")))
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(f32::from(space::S2)))
        .p(px(f32::from(space::S6)))
        .border_1()
        .rounded(px(f32::from(radius::CONTROL)))
        .border_color(paint(border))
        .bg(paint(background))
        .child(
            div()
                .flex()
                .gap(px(f32::from(space::S6)))
                .text_color(paint(Token::InkMuted))
                .children((!named).then(|| card.repo.clone()))
                .child(card.id.clone())
                .children(card.priority.as_ref().map(|span| words(span, theme))),
        )
        .child(
            div()
                .text_color(paint(Token::InkBright))
                .child(card.title.clone()),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(f32::from(space::S6)))
                .children(card.facts.iter().map(|span| words(span, theme))),
        )
        .clickable_unless(card.selected, theme)
        .on_press(WORK_CARD, move |_, window, cx| {
            select(&key, CardAct::Select, window, cx);
        });

    ContextMenu::new(
        SharedString::from(format!("work-card-menu:{}", card.key)),
        face,
        menu(card, server, on),
        theme,
    )
    .into_any_element()
}

pub(crate) fn work_kanban(
    board: &KanbanBoard,
    theme: &Theme,
    scroll: &KanbanScroll,
    server: Server,
    on: &OnCard,
) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let columns = board
        .columns
        .iter()
        .filter_map(|column| Some((column, scroll.columns.get(&column.state)?)))
        .map(|(column, handle)| {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(f32::from(size::KANBAN_COLUMN)))
                .h_full()
                .gap(px(f32::from(space::S6)))
                .child(
                    div()
                        .flex()
                        .gap(px(f32::from(space::S6)))
                        .border_b_1()
                        .border_color(paint(Token::Line))
                        .text_color(paint(Token::InkBright))
                        .child(column.title.clone())
                        .child(
                            div()
                                .text_color(paint(Token::InkMuted))
                                .child(column.cards.len().to_string()),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "work-column:{:?}",
                            column.state
                        )))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .gap(px(f32::from(space::S6)))
                        .overflow_y_scroll()
                        .track_scroll(handle)
                        .children(
                            column
                                .cards
                                .iter()
                                .map(|found| card(found, theme, server, on)),
                        ),
                )
        });

    div()
        .flex()
        .flex_col()
        .size_full()
        .child(lines_view::listed(&board.above, theme))
        .child(
            div()
                .id("work-kanban")
                .flex()
                .flex_1()
                .min_h_0()
                .gap(px(f32::from(space::S6)))
                .p(px(f32::from(space::S6)))
                .overflow_x_scroll()
                .track_scroll(&scroll.across)
                .children(columns),
        )
        .child(lines_view::listed(&board.below, theme))
        .into_any_element()
}
