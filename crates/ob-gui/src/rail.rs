//! A plate per workspace that needs the user, then a count per state for the rest.
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString};
use gpui::{StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{radius, size, space};
use ob_gui_api::{Card, Theme, Token, Workspaces};
use ob_proto::gui::Restore;
use ob_state::Group;

use crate::controls::clickable::Clickable as _;
use crate::count_badge::count_badge;
use crate::lucide::Lucide;
use crate::overlays::tooltip::Tooltip;
use crate::sidebar::{Badge, fleet, rail};
use crate::state_plate::{PlateState, StatePlate};
use crate::workspace_card::{CardLook, one_line};
use crate::workspace_list::Pointer;

pub(crate) type Pick = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub(crate) type Open = Rc<dyn Fn(&mut Window, &mut App)>;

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
        Some(group) => format!("{title}: {}", group.label()),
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
        StatePlate::new(theme, CardLook::removing(card).plate())
    } else if standing.attaching {
        StatePlate::new(theme, CardLook::attaching(card).plate()).icon(Lucide::Ellipsis)
    } else {
        StatePlate::new(theme, CardLook::of(card).plate())
    };
    let face = div()
        .id(SharedString::from(format!("rail-open-{}", card.ws)))
        .p(px(f32::from(space::S4)))
        .rounded(px(f32::from(radius::CONTROL)))
        .clickable(theme)
        .on_click(move |_, window, cx| pick(&name, window, cx))
        .child(state.numbered(theme, number, standing.selected));

    Tooltip::new(
        SharedString::from(format!("rail-{}", card.ws)),
        label(card, standing.attaching),
        face,
        theme,
    )
}

fn count(block: &str, badge: &Badge, theme: &Theme, open: Option<&Open>) -> impl IntoElement {
    let state = PlateState::of(badge.group);
    let face = div()
        .id(SharedString::from(format!(
            "rail-count-{block}-{}",
            badge.group.key()
        )))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(f32::from(space::S4)))
        .w(px(f32::from(size::RAIL) - 1.0))
        .h(px(f32::from(size::CONTROL)))
        .child(
            Icon::new(state.icon())
                .with_size(px(f32::from(size::ICON)))
                .text_color(ink(theme, state.ink())),
        )
        .child(count_badge(badge.names.len()).text_color(ink(theme, Token::InkBright)));
    let face = match open.map(Rc::clone) {
        Some(open) => {
            let key = badge.group.key();
            face.debug_selector(move || format!("fleet-{key}"))
                .clickable(theme)
                .on_click(move |_, window, cx| open(window, cx))
        }
        None => face,
    };

    Tooltip::new(
        SharedString::from(format!("rail-badge-{block}-{}", badge.group.key())),
        format!("{}: {}", badge.group.label(), badge.names.join(", ")),
        face,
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
    let shown = rail(workspaces.cards(), workspaces.listing());
    let line = ink(theme, Token::Line);

    div()
        .id("rail")
        .flex()
        .flex_col()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .size_full()
        .py(px(f32::from(space::S8)))
        .overflow_y_scroll()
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
                .w_full()
                .py(px(f32::from(space::S4)))
                .border_t_1()
                .border_color(line)
                .children(badges.iter().map(|badge| count(block, badge, theme, None)))
        }))
}

pub(crate) fn strip(cards: &[Card], theme: &Theme, open: &Open) -> impl IntoElement {
    let line = ink(theme, Token::Line);

    div()
        .id("fleet-strip")
        .flex()
        .flex_col()
        .items_center()
        .size_full()
        .overflow_y_scroll()
        .children(fleet(cards).into_iter().map(|(block, badges)| {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .items_center()
                .w_full()
                .py(px(f32::from(space::S4)))
                .border_b_1()
                .border_color(line)
                .children(
                    badges
                        .iter()
                        .map(|badge| count(block, badge, theme, Some(open))),
                )
        }))
}
