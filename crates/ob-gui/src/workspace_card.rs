//! `WorkspaceCard`: one workspace of the sidebar. [`CardLook`] holds what the card says; [`card`] draws it.

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, InteractiveElement as _, IntoElement, ParentElement as _};
use gpui::{Div, SharedString, Styled as _, div, px, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Activity, Card, Priority, Theme, Token};
use ob_state::{Group, Segment, StageGroup, segments};

use crate::context_gauge::hot;
use crate::controls::ringed_field;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::overlays::tooltip::Tooltip;
use crate::sidebar::first_open;
use crate::state_plate::{PlateState, StatePlate};

/// The mark of each priority class name, and whether it stands out. An unknown name is drawn as the middle one.
const PRIORITIES: [(&str, Lucide, bool); 6] = [
    ("highest", Lucide::ChevronsUp, true),
    ("high", Lucide::ChevronUp, true),
    ("normal", Lucide::Equal, false),
    ("medium", Lucide::Equal, false),
    ("low", Lucide::ChevronDown, false),
    ("lowest", Lucide::ChevronsDown, false),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PriorityMark {
    pub(crate) icon: Lucide,
    pub(crate) ink: Token,
    pub(crate) name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CardLook {
    plate: PlateState,
    item: Option<String>,
    priority: Option<PriorityMark>,
    title: String,
    title_ink: Token,
    detail: String,
    detail_ink: Token,
    /// The task counts, ahead of the headline so that a narrow card cuts the headline first.
    tasks: Option<String>,
    /// The pending question, on a card that needs the user.
    ask: Option<String>,
    /// The lifecycle bar; empty when the server does not know it.
    bar: Vec<(StageGroup, Segment)>,
    /// The server has not attached to the agent yet, so the plate shows that instead of a state.
    attaching: bool,
}

/// `text` on one line: the card's lines are cut, never wrapped, and a server or agent wrote them.
pub(crate) fn one_line(text: &str) -> String {
    text.replace(char::is_control, " ")
}

fn plate_of(card: &Card) -> PlateState {
    if let Some(group) = card.group.as_deref().and_then(Group::from_key) {
        return PlateState::of(group);
    }
    if card.iceboxed {
        return PlateState::Iceboxed;
    }
    match card.activity {
        Activity::Busy => PlateState::BurningTokens,
        Activity::Waiting => PlateState::Input,
        Activity::Done => PlateState::Done,
        Activity::Idle | Activity::Away => PlateState::Idle,
    }
}

pub(crate) fn priority_of(priority: &Priority) -> PriorityMark {
    let (icon, strong) = PRIORITIES
        .iter()
        .find(|(name, ..)| name.eq_ignore_ascii_case(&priority.name))
        .map_or((Lucide::Equal, false), |&(_, icon, strong)| (icon, strong));

    PriorityMark {
        icon,
        ink: if strong {
            Token::InkBright
        } else {
            Token::InkMuted
        },
        name: priority.name.clone(),
    }
}

/// What a working card says instead of its headline: errors in the last turn first, then a context window running full.
fn warning(card: &Card) -> Option<(String, Token)> {
    let errors = card.face.errors;
    if errors > 0 {
        let noun = if errors == 1 { "error" } else { "errors" };
        return Some((format!("{errors} {noun} in last turn"), Token::StatusFailed));
    }
    card.face
        .context
        .filter(|context| hot(context.pct, 100))
        .map(|context| (format!("context {}%", context.pct), Token::StatusAttention))
}

/// The inks of the title and the headline. Only a state that asks something of the user colours its headline.
const fn inks(plate: PlateState) -> (Token, Token) {
    match plate {
        PlateState::Comments
        | PlateState::Input
        | PlateState::Plan
        | PlateState::Request
        | PlateState::Changes
        | PlateState::Stuck
        | PlateState::CiFailing
        | PlateState::Conflict
        | PlateState::Ready => (Token::Ink, plate.ink()),
        PlateState::BurningTokens | PlateState::Waiting => (Token::Ink, Token::InkMuted),
        PlateState::Idle | PlateState::Done | PlateState::Iceboxed => {
            (Token::InkMuted, Token::InkMuted)
        }
    }
}

impl CardLook {
    pub(crate) const fn plate(&self) -> PlateState {
        self.plate
    }

    pub(crate) fn of(card: &Card) -> Self {
        let face = &card.face;
        let plate = plate_of(card);
        let (title_ink, headline_ink) = inks(plate);
        let (detail, detail_ink) = Some(plate)
            .filter(|plate| *plate == PlateState::BurningTokens)
            .and_then(|_| warning(card))
            .unwrap_or_else(|| {
                let headline = face.detail.as_deref().unwrap_or_default();
                (one_line(headline), headline_ink)
            });
        // the block is a decorator's group while the list is grouped, so the state group says it first
        let needs_you = card.group.as_deref().and_then(Group::from_key).map_or_else(
            || card.block.as_deref() == Some(first_open()),
            |group| group.block().label() == first_open(),
        );

        Self {
            plate,
            item: face.item.clone(),
            priority: face.priority.as_ref().map(priority_of),
            title: one_line(face.title.as_deref().unwrap_or(&card.ws)),
            title_ink,
            detail,
            detail_ink,
            tasks: card.tasks.clone(),
            ask: face.ask.as_deref().filter(|_| needs_you).map(one_line),
            bar: face
                .progress
                .as_ref()
                .map_or_else(Vec::new, |progress| segments(&progress.cells)),
            attaching: false,
        }
    }

    /// The quiet look of a card while the server attaches to its agent: what names it, and nothing of its state.
    pub(crate) fn attaching(card: &Card) -> Self {
        Self {
            plate: PlateState::Idle,
            priority: None,
            title_ink: Token::InkMuted,
            detail: "Attaching to agent".to_owned(),
            detail_ink: Token::InkMuted,
            tasks: None,
            ask: None,
            bar: Vec::new(),
            attaching: true,
            ..Self::of(card)
        }
    }
}

pub(crate) const fn segment_token(segment: Segment) -> Token {
    match segment {
        Segment::NotReached => Token::Line,
        Segment::Done => Token::StatusDone,
        Segment::Running => Token::StatusRunning,
        Segment::Failed => Token::StatusFailed,
        Segment::Merged => Token::StageMerged,
    }
}

fn ink(theme: &Theme, token: Token) -> gpui::Rgba {
    rgb(theme.color(token).hex())
}

/// One rounded track per group of stages.
fn track(bar: &[(StageGroup, Segment)], theme: &Theme) -> impl IntoElement {
    let round = px(f32::from(size::TRACK));

    div()
        .flex()
        .flex_none()
        .gap(px(f32::from(space::S6)))
        .children(bar.chunk_by(|one, next| one.0 == next.0).map(|run| {
            let last = run.len().saturating_sub(1);

            div()
                .flex()
                .gap(px(f32::from(size::TRACK_GAP)))
                .children(run.iter().enumerate().map(|(at, &(_, segment))| {
                    div()
                        .w(px(f32::from(size::TRACK_STEP)))
                        .h(px(f32::from(size::TRACK)))
                        .when(at == 0, |step| step.rounded_l(round))
                        .when(at == last, |step| step.rounded_r(round))
                        .bg(ink(theme, segment_token(segment)))
                }))
        }))
}

/// How a card is marked: the workspace of the open tab is filled, the one the keyboard is on is ringed.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Marks {
    pub(crate) selected: bool,
    pub(crate) ringed: bool,
    /// Drawn on one row: the plate, the item (the title with none) and the lifecycle bar.
    pub(crate) compact: bool,
}

/// One line of a card in `token`'s ink; every line brightens under the pointer.
fn line(group: &SharedString, token: Token, theme: &Theme) -> Div {
    let bright = ink(theme, Token::InkBright);

    div()
        .min_w_0()
        .text_color(ink(theme, token))
        .group_hover(group.clone(), move |style| style.text_color(bright))
}

/// The one row of a compact card.
fn compact_body(look: &CardLook, group: &SharedString, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .child(
            line(group, look.title_ink, theme)
                .flex_1()
                .truncate()
                .child(look.item.clone().unwrap_or_else(|| look.title.clone())),
        )
        .when(!look.bar.is_empty(), |row| {
            row.child(track(&look.bar, theme))
        })
}

/// The title, status and question rows of a card drawn in full.
fn full_body(ws: &str, look: CardLook, group: &SharedString, theme: &Theme) -> Div {
    let line = |token| line(group, token, theme);
    let bright = ink(theme, Token::InkBright);
    let priority = look.priority.map(|mark| {
        let icon = Icon::new(mark.icon)
            .with_size(px(f32::from(size::PRIORITY_ICON)))
            .text_color(ink(theme, mark.ink));
        let id = SharedString::from(format!("priority-{ws}"));
        let label = format!("{} priority", mark.name);

        Tooltip::new(id, label, div().flex_none().child(icon), theme)
    });
    let first = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .children(look.item.map(|item| {
            line(Token::InkMuted)
                .flex_none()
                .typeset(text::READOUT)
                .child(item)
        }))
        .children(priority)
        .child(line(look.title_ink).flex_1().truncate().child(look.title));
    let second = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .min_h(px(f32::from(text::CAPTION.line_height)))
        .when(!look.bar.is_empty(), |row| {
            row.child(track(&look.bar, theme))
        })
        .children(look.tasks.map(|tasks| {
            line(Token::InkMuted)
                .flex_none()
                .typeset(text::CAPTION)
                .child(tasks)
        }))
        .child(
            line(look.detail_ink)
                .flex_1()
                .truncate()
                .typeset(text::CAPTION)
                .child(look.detail),
        );
    let third = look.ask.map(|ask| {
        div()
            .truncate()
            .typeset(text::CAPTION)
            .text_color(bright)
            .child(ask)
    });

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(f32::from(space::S4)))
        .child(first)
        .child(second)
        .children(third)
}

pub(crate) fn card(ws: &str, look: CardLook, marks: Marks, theme: &Theme) -> AnyElement {
    let group = SharedString::from(format!("workspace-card-{ws}"));
    let hull = ink(theme, Token::Hull);
    let tall = look.ask.is_some();
    let height = if marks.compact {
        size::CARD_COMPACT
    } else if tall {
        size::CARD_TALL
    } else {
        size::CARD
    };
    let plate = look.plate;
    let attaching = look.attaching;
    let body = if marks.compact {
        compact_body(&look, &group, theme)
    } else {
        full_body(ws, look, &group, theme)
    };
    let face = div()
        .group(group)
        .flex()
        .flex_none()
        .items_center()
        .w_full()
        .h(px(f32::from(height)))
        .gap(px(f32::from(size::CARD_GAP)))
        .pl(px(f32::from(space::S8)))
        .pr(px(f32::from(size::CARD_GAP)))
        .map(|face| {
            if marks.selected {
                face.bg(ink(theme, Token::Selected))
            } else {
                face.bg(ink(theme, Token::Deck))
                    .hover(move |style| style.bg(hull))
            }
        })
        .child(if attaching {
            StatePlate::new(theme, plate).icon(Lucide::Ellipsis)
        } else {
            StatePlate::new(theme, plate)
        })
        .child(body);
    let ring = marks.ringed.then(|| ink(theme, Token::Focus).into());

    ringed_field(face, ring).into_any_element()
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{Activity, Card, ContextUse, Face, Priority, Token};
    use pretty_assertions::assert_eq;

    use super::{CardLook, Lucide, PlateState};

    fn workspace(group: &str, block: &str, face: Face) -> Card {
        Card {
            ws: "ws1".to_owned(),
            activity: Activity::Busy,
            claims: Vec::new(),
            iceboxed: false,
            blocked: false,
            group: Some(group.to_owned()),
            waiting_since: None,
            face,
            block: Some(block.to_owned()),
            tasks: None,
            since: None,
            background: false,
        }
    }

    fn working(face: Face) -> CardLook {
        CardLook::of(&workspace("burning-tokens", "active", face))
    }

    #[test]
    fn an_attaching_card_names_the_workspace_and_nothing_of_its_state() {
        let card = Card {
            tasks: Some("2 left".to_owned()),
            ..workspace("working", "active", Face::default())
        };

        let look = CardLook::attaching(&card);

        assert_eq!(
            (
                look.title.as_str(),
                look.detail.as_str(),
                look.plate,
                look.tasks
            ),
            ("ws1", "Attaching to agent", PlateState::Idle, None)
        );
    }

    #[test]
    fn a_card_carries_its_task_counts() {
        let card = Card {
            tasks: Some("2 left".to_owned()),
            since: None,
            background: false,
            ..workspace("working", "active", Face::default())
        };

        assert_eq!(CardLook::of(&card).tasks.as_deref(), Some("2 left"));
    }

    #[test]
    fn a_priority_class_is_marked_by_its_name() {
        let cases = [
            ("highest", Lucide::ChevronsUp, Token::InkBright),
            ("High", Lucide::ChevronUp, Token::InkBright),
            ("normal", Lucide::Equal, Token::InkMuted),
            ("medium", Lucide::Equal, Token::InkMuted),
            ("low", Lucide::ChevronDown, Token::InkMuted),
            ("lowest", Lucide::ChevronsDown, Token::InkMuted),
            ("urgent", Lucide::Equal, Token::InkMuted),
        ];
        for (name, icon, ink) in cases {
            let look = working(Face {
                priority: Some(Priority {
                    name: name.to_owned(),
                    icon: String::new(),
                }),
                ..Face::default()
            });
            let mark = look.priority.map(|mark| (mark.icon, mark.ink));

            assert_eq!(mark, Some((icon, ink)), "{name}");
        }
    }

    #[test]
    fn the_title_is_one_line_and_falls_back_to_the_workspace() {
        let cases = [
            (None, "ws1"),
            (Some("add x"), "add x"),
            (Some("add\nx"), "add x"),
        ];
        for (title, want) in cases {
            let look = working(Face {
                title: title.map(str::to_owned),
                ..Face::default()
            });

            assert_eq!(look.title, want);
        }
    }

    #[test]
    fn only_a_card_that_needs_you_shows_its_question() {
        let cases = [
            (
                "waiting-for-input",
                "needs you",
                Some("Keep it?"),
                Some("Keep it?"),
            ),
            ("waiting-for-input", "needs you", None, None),
            ("burning-tokens", "active", Some("Keep it?"), None),
            // under a decorator's group the block is not a state one
            (
                "waiting-for-input",
                "web",
                Some("Keep it?"),
                Some("Keep it?"),
            ),
        ];
        for (group, block, ask, want) in cases {
            let face = Face {
                ask: ask.map(str::to_owned),
                ..Face::default()
            };
            let look = CardLook::of(&workspace(group, block, face));

            assert_eq!(look.ask.as_deref(), want, "{block}");
        }
    }

    #[test]
    fn a_working_card_warns_of_errors_then_of_a_full_context() {
        // context used, errors in the last turn, the detail line and its ink
        let cases = [
            (70, 0, "implement", Token::InkMuted),
            (71, 0, "context 71%", Token::StatusAttention),
            (71, 1, "1 error in last turn", Token::StatusFailed),
            (10, 2, "2 errors in last turn", Token::StatusFailed),
        ];
        for (pct, errors, detail, ink) in cases {
            let look = working(Face {
                detail: Some("implement".to_owned()),
                context: Some(ContextUse {
                    pct,
                    compacted: false,
                }),
                errors,
                ..Face::default()
            });

            assert_eq!((look.detail.as_str(), look.detail_ink), (detail, ink));
        }
    }

    #[test]
    fn a_card_that_is_not_working_keeps_its_headline_in_its_state_colour() {
        let cases = [
            ("ci-failing", Token::StatusFailed),
            ("plan-to-approve", Token::StatusAttention),
            ("waiting-on-others", Token::InkMuted),
            ("idle", Token::InkMuted),
        ];
        for (group, ink) in cases {
            let face = Face {
                detail: Some("headline".to_owned()),
                errors: 3,
                ..Face::default()
            };
            let look = CardLook::of(&workspace(group, "active", face));

            assert_eq!(
                (look.detail.as_str(), look.detail_ink),
                ("headline", ink),
                "{group}"
            );
        }
    }

    #[test]
    fn a_row_with_no_group_takes_its_plate_from_the_agent() {
        let mut card = workspace("burning-tokens", "active", Face::default());
        card.group = None;
        card.activity = Activity::Waiting;

        assert_eq!(CardLook::of(&card).plate, PlateState::Input);
    }
}
