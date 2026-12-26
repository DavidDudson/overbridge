use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Card, Theme, Token};

use crate::agent_status::{AgentState, AgentStatus};
use crate::fonts::Typeset as _;
use crate::state_plate::PlateState;
use crate::workspace_card::CardLook;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentRow {
    ws: String,
    state: AgentState,
    id: String,
    title: String,
    doing: String,
}

pub(crate) fn rows(cards: &[Card]) -> Vec<AgentRow> {
    cards
        .iter()
        .map(|card| {
            let look = CardLook::of(card);
            AgentRow {
                ws: card.ws.clone(),
                state: state_of(look.plate()),
                id: look.item().unwrap_or(&card.ws).to_owned(),
                title: look.title().to_owned(),
                doing: look.detail().to_owned(),
            }
        })
        .collect()
}

const fn state_of(plate: PlateState) -> AgentState {
    match plate {
        PlateState::Comments
        | PlateState::Input
        | PlateState::Plan
        | PlateState::Request
        | PlateState::Changes
        | PlateState::Stuck
        | PlateState::Ready => AgentState::NeedsYou,
        PlateState::CiFailing | PlateState::Conflict => AgentState::Failed,
        PlateState::BurningTokens => AgentState::Running,
        PlateState::WaitingOnChecks | PlateState::WaitingOnOthers => AgentState::Queued,
        PlateState::Idle | PlateState::Iceboxed => AgentState::Idle,
        PlateState::Done => AgentState::Done,
    }
}

pub(crate) type Open = Rc<dyn Fn(&str, &mut Window, &mut App)>;

pub(crate) fn list(theme: &Theme, rows: Vec<AgentRow>, open: &Open) -> AnyElement {
    let ink = |token: Token| rgb(theme.color(token).hex());
    let hover = ink(Token::Hull);
    let entries = rows.into_iter().enumerate().map(|(index, row)| {
        let open = Rc::clone(open);
        let ws = row.ws.clone();
        div()
            .id(("agent-row", index))
            .debug_selector(move || format!("agent-row-{index}"))
            .flex()
            .gap(px(f32::from(space::S8)))
            .px(px(f32::from(space::S12)))
            .py(px(f32::from(space::S6)))
            .hover(move |style| style.bg(hover))
            .on_click(move |_, window, cx| open(&ws, window, cx))
            .child(AgentStatus::new(row.state, theme).glyph_only())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .gap(px(f32::from(space::S6)))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(ink(Token::InkMuted))
                                    .child(row.id),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(ink(Token::InkBright))
                                    .child(row.title),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .typeset(text::LABEL)
                            .text_color(ink(Token::InkMuted))
                            .child(row.doing),
                    ),
            )
    });

    div()
        .size_full()
        .flex()
        .flex_col()
        .border_l_1()
        .border_color(ink(Token::Line))
        .child(
            div()
                .flex_none()
                .px(px(f32::from(space::S12)))
                .py(px(f32::from(space::S6)))
                .border_b_1()
                .border_color(ink(Token::Line))
                .text_color(ink(Token::InkBright))
                .child("Agents"),
        )
        .child(
            div()
                .id("agent-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(entries),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{Activity, Card, Face};
    use pretty_assertions::assert_eq;

    use super::{AgentRow, AgentState, rows};

    fn card(ws: &str, group: &str, item: Option<&str>, title: Option<&str>) -> Card {
        Card {
            ws: ws.to_owned(),
            activity: Activity::Idle,
            claims: Vec::new(),
            iceboxed: false,
            blocked: false,
            group: Some(group.to_owned()),
            waiting_since: None,
            face: Face {
                item: item.map(str::to_owned),
                title: title.map(str::to_owned),
                detail: Some(format!("{ws} headline")),
                ..Face::default()
            },
            block: None,
            tasks: Some("1/3".to_owned()),
            since: None,
            background: false,
        }
    }

    #[test]
    fn a_row_per_card_in_order_with_its_state_id_title_and_headline() {
        let cards = [
            card("b", "burning-tokens", Some("#7"), Some("Fix it")),
            card("a", "ci-failing", None, None),
        ];

        let row = |ws: &str, state, id: &str, title: &str, doing: &str| AgentRow {
            ws: ws.to_owned(),
            state,
            id: id.to_owned(),
            title: title.to_owned(),
            doing: doing.to_owned(),
        };
        assert_eq!(
            rows(&cards),
            [
                row("b", AgentState::Running, "#7", "Fix it", "b headline"),
                row("a", AgentState::Failed, "a", "a", "a headline"),
            ]
        );
    }
}
