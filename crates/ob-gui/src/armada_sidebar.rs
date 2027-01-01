//! The Armada sidebar: the armadas as cards in folding sections.

use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, rgb,
};
use ob_gui_api::control_ids::ARMADA_SELECT;
use ob_gui_api::metrics::text;
use ob_gui_api::{Theme, Token};
use ob_gui_views::{ArmadaEntry, ArmadaStanding};
use ob_state::Group;

use super::{Shell, armada_hands, armada_host, review_sidebar};
use crate::armadas;
use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::fonts::Typeset as _;
use crate::overlays::context_menu::ContextMenu;
use crate::state_plate::PlateState;
use crate::workspace_list::{self, Head};

const fn plate_of(standing: ArmadaStanding) -> PlateState {
    match standing {
        ArmadaStanding::NeedsYou => PlateState::of(Group::WaitingForInput),
        ArmadaStanding::Running => PlateState::BurningTokens,
        ArmadaStanding::Paused => PlateState::Paused,
        ArmadaStanding::Unreadable => PlateState::CiFailing,
        ArmadaStanding::Done | ArmadaStanding::Closed => PlateState::Done,
    }
}

fn ink(theme: &Theme, token: Token) -> gpui::Rgba {
    rgb(theme.color(token).hex())
}

fn card(this: &Shell, entry: ArmadaEntry, cx: &Context<'_, Shell>) -> AnyElement {
    let theme = &this.launched.theme;
    let workspaces = this.controller.workspaces();
    let head = workspaces
        .armadas()
        .iter()
        .find(|head| head.name == entry.name);
    // the rail's plate, so the two never disagree
    let plate = head.map_or_else(
        || plate_of(entry.standing),
        |head| armadas::worst(head, workspaces.cards()),
    );
    let plate_ink = head.and_then(|head| armadas::worst_ink(head, workspaces.cards()));
    let name = SharedString::from(entry.name.clone());
    let body = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .truncate()
                .text_color(ink(theme, Token::InkBright))
                .child(name.clone()),
        )
        .child(
            div()
                .truncate()
                .typeset(text::CAPTION)
                .text_color(ink(theme, Token::InkMuted))
                .child(entry.count),
        )
        .children(entry.word.map(|word| {
            div()
                .truncate()
                .typeset(text::CAPTION)
                .text_color(ink(theme, word.token))
                .child(word.text)
        }));
    let face = review_sidebar::card_face(theme, (plate, plate_ink), (0.0, entry.selected), body);
    if !entry.readable {
        return face.flex_none().into_any_element();
    }
    let of = entry.name.clone();
    let row = div()
        .id(SharedString::from(format!("armada-card-{name}")))
        .debug_selector({
            let name = name.clone();
            move || format!("armada-card-{name}")
        })
        .flex_none()
        .on_press(
            ARMADA_SELECT,
            cx.listener(move |shell, _: &ClickEvent, window, cx| {
                armada_host::select(shell, &of, window, cx);
            }),
        )
        .child(face.clickable_unless(entry.selected, theme));
    let Some(head) = head else {
        return row.into_any_element();
    };
    let menu = workspace_list::armada_menu(head, &armada_hands(cx, this.link.state()));

    ContextMenu::new(
        SharedString::from(format!("armada-card-menu-{name}")),
        row,
        menu,
        theme,
    )
    .into_any_element()
}

pub(super) fn body(this: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let sections = this.tabs.armada_shown().sections().unwrap_or_default();
    let rows = sections.into_iter().flat_map(|section| {
        let standing = section.standing;
        let head = Head {
            block: standing.title(),
            name: standing.title().to_owned(),
            ink: None,
            open: section.open,
            count: section.cards.len(),
            ringed: false,
            badges: Vec::new(),
            icon: Some(plate_of(standing)),
        };
        let head = review_sidebar::section_head(
            this,
            &head,
            move |shell| shell.tabs.armada().toggle_section(standing),
            cx,
        );
        let cards = section
            .cards
            .into_iter()
            .filter(move |_| section.open)
            .map(|entry| card(this, entry, cx));

        std::iter::once(head).chain(cards)
    });

    div()
        .id("armada-sidebar")
        .size_full()
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .children(rows.collect::<Vec<_>>())
        .into_any_element()
}
