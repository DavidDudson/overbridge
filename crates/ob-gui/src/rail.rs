//! A plate per workspace that needs the user, then a count per state for the rest.
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString};
use gpui::{StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb};
use ob_gui_api::control_ids::{RAIL_ARMADA, RAIL_STATE, RAIL_WORKSPACE};
use ob_gui_api::metrics::{radius, size, space};
use ob_gui_api::{ArmadaHead, Card, Theme, Token, Workspaces};
use ob_proto::gui::Restore;
use ob_state::Group;

use crate::armadas;
use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::count_badge::count_badge;
use crate::lucide::Lucide;
use crate::overlays::context_menu::ContextMenu;
use crate::overlays::tooltip::Tooltip;
use crate::sidebar::{Badge, rail};
use crate::state_glyph::StateGlyph;
use crate::state_plate::{PlateState, StatePlate};
use crate::workspace_card::{CardLook, one_line};
use crate::workspace_list::{ArmadaHands, Pointer, armada_menu};

pub(crate) type Pick = Rc<dyn Fn(&str, &mut Window, &mut App)>;

fn ink(theme: &Theme, token: Token) -> gpui::Rgba {
    rgb(theme.color(token).hex())
}

#[derive(Debug, Clone, Copy)]
struct Standing {
    selected: bool,
    attaching: bool,
    removing: bool,
}

fn label(card: &Card, attaching: bool) -> String {
    let title = one_line(card.face.title.as_deref().unwrap_or(&card.ws));

    match card.group.as_deref().and_then(Group::from_key) {
        _ if attaching => format!("{title}: attaching to agent\u{2026}"),
        Some(group) => format!(
            "{title}: {}",
            card.face
                .state_look
                .label
                .as_deref()
                .unwrap_or_else(|| group.label())
        ),
        None => title,
    }
}

fn plate(
    card: &Card,
    number: Option<usize>,
    standing: Standing,
    theme: &Theme,
    pick: &Pick,
) -> impl IntoElement {
    let name = card.ws.clone();
    let pick = Rc::clone(pick);
    let state = if standing.removing {
        CardLook::removing(card).state_plate(theme)
    } else if standing.attaching {
        CardLook::attaching(card)
            .state_plate(theme)
            .icon(Lucide::Ellipsis)
    } else {
        CardLook::of(card).state_plate(theme)
    };
    let shown = card.ws.clone();
    let face = div()
        .id(SharedString::from(format!("rail-open-{}", card.ws)))
        .debug_selector(move || format!("rail-plate-{shown}"))
        .p(px(f32::from(space::S4)))
        .rounded(px(f32::from(radius::CONTROL)))
        .clickable(theme)
        .on_press(RAIL_WORKSPACE, move |_, window, cx| pick(&name, window, cx))
        .child(state.numbered(theme, number, standing.selected));

    Tooltip::new(
        SharedString::from(format!("rail-{}", card.ws)),
        label(card, standing.attaching),
        face,
        theme,
    )
}

/// A click opens the state's first workspace in list order.
fn count(block: &str, badge: &Badge, theme: &Theme, pick: &Pick) -> impl IntoElement {
    let state = PlateState::of(badge.group);
    let state_ink = badge.ink();
    let key = badge.group.key();
    let pick = Rc::clone(pick);
    let first = badge.names.first().cloned().unwrap_or_default();
    let face = div()
        .id(SharedString::from(format!(
            "rail-count-{block}-{}",
            badge.group.key()
        )))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .w(px(f32::from(size::RAIL) - 1.0))
        .h(px(f32::from(size::CONTROL)))
        .child(
            div()
                .debug_selector(move || format!("rail-{key}-icon"))
                .child(StateGlyph::new(state.glyph(), ink(theme, state_ink))),
        )
        .child(
            count_badge(badge.names.len())
                .debug_selector(move || format!("rail-{key}-count"))
                .text_color(ink(theme, Token::InkBright)),
        )
        .debug_selector(move || format!("rail-{key}"))
        .clickable(theme)
        .on_press(RAIL_STATE, move |_, window, cx| pick(&first, window, cx));

    Tooltip::new(
        SharedString::from(format!("rail-badge-{block}-{}", badge.group.key())),
        format!("{}: {}", badge.label(), badge.names.join(", ")),
        face,
        theme,
    )
}

/// The Armada screen's rail: one plate per armada, picked by name.
pub(crate) fn armadas(
    workspaces: &Workspaces,
    selected: Option<&str>,
    theme: &Theme,
    pick: &Pick,
    hands: &ArmadaHands,
) -> impl IntoElement {
    div()
        .id("rail")
        .flex()
        .flex_col()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .size_full()
        .py(px(f32::from(space::S8)))
        .overflow_y_scroll()
        .children(workspaces.armadas().iter().map(|head| {
            let press = (head.name.clone(), Rc::clone(pick));
            let lit = selected == Some(head.name.as_str());

            armada_plate(head, workspaces, (lit, Some(press)), theme, hands)
        }))
}

/// A click opens the armada's first workspace in list order.
fn opening_plate(
    head: &ArmadaHead,
    workspaces: &Workspaces,
    theme: &Theme,
    pick: &Pick,
    hands: &ArmadaHands,
) -> impl IntoElement {
    let focused = workspaces.focused();
    let lit = focused.is_some_and(|ws| head.members.contains(ws));
    // With no workspace listed there is nothing to open.
    let press = workspaces
        .cards()
        .iter()
        .find(|card| head.members.contains(&card.ws))
        .map(|card| (card.ws.clone(), Rc::clone(pick)));

    armada_plate(head, workspaces, (lit, press), theme, hands)
}

fn armada_plate(
    head: &ArmadaHead,
    workspaces: &Workspaces,
    (lit, press): (bool, Option<(String, Pick)>),
    theme: &Theme,
    hands: &ArmadaHands,
) -> impl IntoElement {
    let cards = workspaces.cards();
    let shown = head.name.clone();
    let face = div()
        .id(SharedString::from(format!(
            "rail-armada-open-{}",
            head.name
        )))
        .debug_selector(move || format!("rail-armada-{shown}"))
        .flex_none()
        .p(px(f32::from(space::S4)))
        .rounded(px(f32::from(radius::CONTROL)))
        .child(
            StatePlate::new(theme, armadas::worst(head, cards))
                .recolored(theme, armadas::worst_ink(head, cards))
                .icon(Lucide::Flag)
                .numbered(theme, None, lit),
        );
    let face = match press {
        Some((target, pick)) => face
            .clickable(theme)
            .on_press(RAIL_ARMADA, move |_, window, cx| pick(&target, window, cx)),
        None => face,
    };

    let tip = Tooltip::new(
        SharedString::from(format!("rail-armada-{}", head.name)),
        format!("{}: {}/{} landed", head.name, head.landed, head.total),
        face,
        theme,
    );
    ContextMenu::new(
        SharedString::from(format!("rail-armada-menu-{}", head.name)),
        tip,
        armada_menu(head, hands),
        theme,
    )
}

/// What this window knows about a card beyond the server's read.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Marks<'a> {
    pub(crate) restore: Option<&'a Restore>,
    pub(crate) leaving: &'a HashMap<String, Option<String>>,
}

pub(crate) fn plates(
    workspaces: &Workspaces,
    theme: &Theme,
    pick: &Pick,
    pointer: &Pointer,
    marks: Marks<'_>,
) -> impl IntoElement {
    let shown = rail(
        workspaces.cards(),
        workspaces.armadas(),
        workspaces.listing(),
    );
    let line = ink(theme, Token::Line);
    let heads: Vec<_> = workspaces
        .armadas()
        .iter()
        .map(|head| opening_plate(head, workspaces, theme, pick, &pointer.armada))
        .collect();
    let rule = (!heads.is_empty()).then(|| div().flex_none().w_full().h(px(1.0)).bg(line));

    div()
        .id("rail")
        .flex()
        .flex_col()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .size_full()
        .py(px(f32::from(space::S8)))
        .overflow_y_scroll()
        .children(heads)
        .children(rule)
        .children(shown.plates.into_iter().map(|(card, number)| {
            let selected = workspaces.focused() == Some(card.ws.as_str());

            let attaching = marks
                .restore
                .is_some_and(|restore| restore.pending.contains(&card.ws));
            let standing = Standing {
                selected,
                attaching,
                removing: marks.leaving.contains_key(&card.ws),
            };
            let hover = Rc::clone(&pointer.hover);
            let hovered = card.ws.clone();

            div()
                .id(SharedString::from(format!("rail-card-{}", card.ws)))
                .on_hover(move |over, window, cx| hover(&hovered, *over, window, cx))
                .flex_none()
                .child(plate(card, number, standing, theme, pick))
        }))
        .children(shown.rest.into_iter().map(|(block, badges)| {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .items_center()
                .gap(px(f32::from(space::S4)))
                .w_full()
                .py(px(f32::from(space::S4)))
                .border_t_1()
                .border_color(line)
                .children(badges.iter().map(|badge| count(block, badge, theme, pick)))
        }))
}
