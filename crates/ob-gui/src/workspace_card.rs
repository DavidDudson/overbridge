use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, InteractiveElement as _, IntoElement, ParentElement as _};
use gpui::{Div, SharedString, Styled as _, div, px, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{
    Activity, Card, CiMark, Claim, Face, HoldFace, Priority, Query, StepList, Theme, Token,
};
use ob_state::{Group, Segment, StageGroup, segments};

use crate::ci_view;
use crate::context_gauge::hot;
use crate::controls::clickable::Clickable as _;
use crate::controls::ringed_field;
use crate::fonts::Typeset as _;
use crate::hold;
use crate::lucide::Lucide;
use crate::match_text::marked;
use crate::overlays::tooltip::Tooltip;
use crate::sidebar::opens_first;
use crate::state_plate::{PlateState, StatePlate};
use crate::step_list::meter;

/// The box under the plate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tag {
    /// The ticket, else the first PR.
    label: String,
    /// What the hover lists; set with more than one PR, which draws the box double.
    list: Option<String>,
}

/// `repo #1 #2` for each claim, a stack's PRs bottom first.
fn repo_line(claims: &[Claim]) -> Option<String> {
    let repos: Vec<String> = claims
        .iter()
        .map(|claim| {
            let numbers = prs_of(claim).iter().map(|pr| format!(" #{pr}"));

            one_line(&claim.repo) + &numbers.collect::<String>()
        })
        .collect();

    (!repos.is_empty()).then(|| repos.join(" \u{b7} "))
}

fn prs_of(claim: &Claim) -> &[u64] {
    if claim.stack.is_empty() {
        claim.pr.as_slice()
    } else {
        &claim.stack
    }
}

fn tag_of(item: Option<&str>, claims: &[Claim]) -> Option<Tag> {
    let prs: Vec<String> = claims
        .iter()
        .flat_map(|claim| {
            let numbers = prs_of(claim);
            let of = numbers.len();

            numbers.iter().zip(1..).map(move |(pr, layer)| {
                let place = if claim.stack.is_empty() {
                    String::new()
                } else {
                    format!(" \u{b7} {layer} of {of}")
                };

                format!("{} #{pr}{place}", one_line(&claim.repo))
            })
        })
        .collect();
    let label = item.map(one_line).or_else(|| {
        claims
            .iter()
            .find_map(|claim| prs_of(claim).first())
            .map(|pr| format!("#{pr}"))
    })?;
    let list = (prs.len() > 1).then(|| {
        let lines: Vec<String> = item.map(one_line).into_iter().chain(prs).collect();

        lines.join("\n")
    });

    Some(Tag { label, list })
}

/// By priority class name: mark and whether it stands out. An unknown name draws as the middle one.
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
    plate_ink: Option<Token>,
    item: Option<String>,
    priority: Option<PriorityMark>,
    title: String,
    title_ink: Token,
    repos: Option<String>,
    tag: Option<Tag>,
    detail: String,
    detail_ink: Token,
    hold: Option<(Lucide, Token)>,
    /// Ahead of the headline, so a narrow card cuts the headline first.
    tasks: Option<String>,
    /// On a card that needs the user.
    ask: Option<String>,
    /// The hint to icebox it.
    idle: Option<String>,
    /// Empty when the server does not know it.
    bar: Vec<(StageGroup, Segment)>,
    /// Stands in for the bar.
    steps: Option<StepList>,
    ci: Option<CiMark>,
    /// Shown on the plate instead of a state.
    attaching: bool,
    /// What a search looks for, to mark in the lines that hold it.
    query: Query,
    /// What it found in text no other line draws.
    elsewhere: Option<String>,
    /// Its armada finishes this item first.
    focus: bool,
}

/// Control characters are dropped, as a server or agent wrote the text.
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

/// Only a card that names a ticket is marked.
pub(crate) fn priority_mark(face: &Face) -> Option<PriorityMark> {
    face.item
        .as_ref()
        .and(face.priority.as_ref())
        .map(priority_of)
}

fn priority_of(priority: &Priority) -> PriorityMark {
    priority_named(&priority.name)
}

pub(crate) fn priority_named(wanted: &str) -> PriorityMark {
    let (icon, strong) = PRIORITIES
        .iter()
        .find(|(name, ..)| name.eq_ignore_ascii_case(wanted))
        .map_or((Lucide::Equal, false), |&(_, icon, strong)| (icon, strong));

    PriorityMark {
        icon,
        ink: if strong {
            Token::InkBright
        } else {
            Token::InkMuted
        },
        name: wanted.to_owned(),
    }
}

fn idle_hint(days: u64) -> String {
    let unit = if days == 1 { "day" } else { "days" };

    format!("Drafts idle {days} {unit}. Icebox it?")
}

/// Errors in the last turn come before a context window running full.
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

impl CardLook {
    pub(crate) const fn plate(&self) -> PlateState {
        self.plate
    }

    pub(crate) fn state_plate(&self, theme: &Theme) -> StatePlate {
        StatePlate::new(theme, self.plate).recolored(theme, self.plate_ink)
    }

    pub(crate) fn of(card: &Card) -> Self {
        let face = &card.face;
        let plate = plate_of(card);
        let (detail, detail_ink) = Some(plate)
            .filter(|plate| *plate == PlateState::BurningTokens)
            .and_then(|_| warning(card))
            .unwrap_or_else(|| {
                let headline = face.detail.as_deref().unwrap_or_default();
                (one_line(headline), Token::InkMuted)
            });
        // The block is a decorator's group while the list is grouped, so the state group says it first.
        let needs_you = card.group.as_deref().and_then(Group::from_key).map_or_else(
            || card.block.as_deref().is_some_and(opens_first),
            |group| group.waits_on_user(face.logged_out),
        );

        Self {
            plate,
            plate_ink: face.state_look.ink,
            item: face.item.clone(),
            priority: priority_mark(face),
            title: one_line(face.title.as_deref().unwrap_or(&card.ws)),
            title_ink: Token::Ink,
            repos: repo_line(&card.claims),
            tag: tag_of(face.item.as_deref(), &card.claims),
            detail,
            detail_ink,
            tasks: card.tasks.clone(),
            ask: face.ask.as_deref().filter(|_| needs_you).map(one_line),
            idle: face.idle_days.map(idle_hint),
            bar: face
                .progress
                .as_ref()
                .filter(|_| face.steps.is_none())
                .map_or_else(Vec::new, |progress| segments(&progress.cells)),
            steps: face.steps.clone(),
            ci: CiMark::of_claims(&card.claims),
            attaching: false,
            hold: None,
            query: Query::default(),
            elsewhere: None,
            focus: false,
        }
        .held(face.hold.as_ref())
    }

    /// The line under the title, with its colour.
    pub(crate) fn headline(&self) -> (&str, Token) {
        (&self.detail, self.detail_ink)
    }

    /// Marks what `query` finds, and names what it found when the card draws it nowhere.
    pub(crate) fn searched(self, card: &Card, query: &Query, compact: bool) -> Self {
        let tag = self.tag.as_ref().map(|tag| tag.label.clone());
        let drawn = if compact {
            vec![Some(
                self.item.clone().unwrap_or_else(|| self.title.clone()),
            )]
        } else {
            vec![Some(self.title.clone()), self.repos.clone(), tag.clone()]
        };
        let drawn: Vec<String> = drawn.into_iter().flatten().collect();
        let headings = [
            ("title", Some(self.title.as_str())),
            ("repo", self.repos.as_deref()),
            ("PR", tag.as_deref()),
        ];
        let headings = headings
            .into_iter()
            .filter_map(|(what, text)| Some((what, text?)));
        let missing = query.missing_from(&drawn);
        let branches = card.claims.iter().filter_map(|claim| {
            let branch = claim.branch.as_deref()?;

            Some(("branch", branch))
        });
        let item = card.face.item.as_deref().map(|item| ("ticket", item));
        let elsewhere = headings
            .chain(branches)
            .chain([("workspace", card.ws.as_str())])
            .chain(item)
            .find(|(_, text)| !missing.is_empty() && !missing.ranges(text).is_empty())
            .map(|(what, text)| format!("{what} {}", one_line(text)));

        Self {
            query: query.clone(),
            elsewhere,
            ..self
        }
    }

    /// Why it is held takes the headline's line.
    fn held(self, hold: Option<&HoldFace>) -> Self {
        let Some(hold) = hold else {
            return self;
        };
        let (mark, ink) = hold::icon(hold.kind);

        Self {
            detail: one_line(&hold.label),
            detail_ink: ink,
            hold: Some((mark, ink)),
            ..self
        }
    }

    pub(crate) fn removing(card: &Card) -> Self {
        Self {
            plate: PlateState::Removing,
            plate_ink: None,
            detail: "Removing\u{2026}".to_owned(),
            attaching: false,
            ..Self::attaching(card)
        }
    }

    /// Lime number and title, and a mark that says why without the colour.
    pub(crate) fn focused(self) -> Self {
        let title_ink = if self.title_ink == Token::InkMuted {
            Token::InkMuted
        } else {
            Token::FocusItem
        };
        Self {
            focus: true,
            title_ink,
            ..self
        }
    }

    /// The card of a workspace whose armada item is stalled: the failed plate and why.
    pub(crate) fn stalled(card: &Card, why: &str) -> Self {
        let detail = if why.is_empty() {
            "Stalled".to_owned()
        } else {
            format!("Stalled: {why}")
        };

        Self {
            plate: PlateState::Stuck,
            plate_ink: card.face.state_look.stuck,
            detail,
            detail_ink: Token::StatusFailed,
            ..Self::of(card)
        }
    }

    /// What names the card and nothing of its state.
    pub(crate) fn attaching(card: &Card) -> Self {
        Self {
            plate: PlateState::Idle,
            plate_ink: card.face.state_look.idle,
            priority: None,
            title_ink: Token::InkMuted,
            detail: "Attaching to agent\u{2026}".to_owned(),
            detail_ink: Token::InkMuted,
            hold: None,
            tasks: None,
            ask: None,
            idle: None,
            bar: Vec::new(),
            steps: None,
            ci: None,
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

/// The open tab's workspace is filled, the keyboard's is ringed.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Marks {
    pub(crate) selected: bool,
    pub(crate) ringed: bool,
    /// One row: the plate, the item (the title when there is none) and the lifecycle bar.
    pub(crate) compact: bool,
}

/// Every line brightens under the pointer.
fn line(group: &SharedString, token: Token, theme: &Theme) -> Div {
    let bright = ink(theme, Token::InkBright);

    div()
        .min_w_0()
        .text_color(ink(theme, token))
        .group_hover(group.clone(), move |style| style.text_color(bright))
}

fn hold_mark(hold: (Lucide, Token), theme: &Theme) -> Icon {
    Icon::new(hold.0)
        .with_size(px(f32::from(size::PRIORITY_ICON)))
        .text_color(ink(theme, hold.1))
}

fn idle_line(hint: String, group: &SharedString, theme: &Theme) -> Div {
    line(group, Token::InkMuted, theme)
        .truncate()
        .typeset(text::CAPTION)
        .child(hint)
}

/// Names what a search found in text the card does not draw.
fn found_line(look: &CardLook, group: &SharedString, theme: &Theme) -> Option<Div> {
    look.elsewhere.as_ref().map(|found| {
        line(group, Token::InkMuted, theme)
            .truncate()
            .typeset(text::CAPTION)
            .child(marked(found.clone(), &look.query))
    })
}

fn focus_mark(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .typeset(text::CAPTION)
        .text_color(ink(theme, Token::FocusItem))
        .child(
            Icon::new(Lucide::Target)
                .with_size(px(f32::from(size::PRIORITY_ICON)))
                .text_color(ink(theme, Token::FocusItem)),
        )
        .child("focus")
}

fn compact_body(ws: &str, look: &CardLook, group: &SharedString, theme: &Theme) -> Div {
    let row = div()
        .flex()
        .min_w_0()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .child(
            line(group, look.title_ink, theme)
                .flex_1()
                .truncate()
                .child(marked(
                    look.item.clone().unwrap_or_else(|| look.title.clone()),
                    &look.query,
                )),
        )
        .children(look.focus.then(|| focus_mark(theme)))
        .children(look.hold.map(|hold| hold_mark(hold, theme)))
        .when(!look.bar.is_empty(), |row| {
            row.child(track(&look.bar, theme))
        })
        .children(
            look.steps
                .as_ref()
                .map(|steps| step_meter(steps, line(group, Token::InkMuted, theme), theme)),
        )
        .children(look.ci.map(|mark| {
            let id = SharedString::from(format!("ci-{ws}"));

            Tooltip::new(id, ci_view::words(mark), ci_view::mark(mark, theme), theme)
        }));

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(row)
        .children(look.idle.clone().map(|hint| idle_line(hint, group, theme)))
        .children(found_line(look, group, theme))
}

/// The meter and its count.
fn step_meter(steps: &StepList, count: Div, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .child(meter(steps, theme))
        .child(
            count
                .flex_none()
                .typeset(text::CAPTION)
                .child(steps.count()),
        )
}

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
        .items_start()
        .gap(px(f32::from(space::S6)))
        .children(priority)
        .child(
            line(look.title_ink)
                .flex_1()
                .child(marked(look.title, &look.query)),
        );
    let repos = look.repos.map(|repos| {
        line(Token::InkMuted)
            .typeset(text::CAPTION)
            .child(marked(repos, &look.query))
    });
    let elsewhere = look.elsewhere.map(|found| {
        line(Token::InkMuted)
            .truncate()
            .typeset(text::CAPTION)
            .child(marked(found, &look.query))
    });
    let second = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .min_h(px(f32::from(text::CAPTION.line_height)))
        .children(look.focus.then(|| focus_mark(theme)))
        .children(look.hold.map(|hold| hold_mark(hold, theme)))
        .when(!look.bar.is_empty(), |row| {
            row.child(track(&look.bar, theme))
        })
        .children(
            look.steps
                .as_ref()
                .map(|steps| step_meter(steps, line(Token::InkMuted), theme)),
        )
        .children(look.ci.map(|mark| {
            let id = SharedString::from(format!("ci-{ws}"));

            Tooltip::new(id, ci_view::words(mark), ci_view::mark(mark, theme), theme)
        }))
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
        .children(repos)
        .children(elsewhere)
        .child(second)
        .children(third)
        .children(look.idle.map(|hint| idle_line(hint, group, theme)))
}

/// A second box behind it says there is more than one PR.
fn tag_box(ws: &str, tag: Tag, token: Token, query: &Query, theme: &Theme) -> AnyElement {
    let outline = || {
        div()
            .border_1()
            .border_color(ink(theme, Token::Edge))
            .rounded(px(f32::from(radius::CONTROL)))
    };
    let label = div()
        .whitespace_nowrap()
        .typeset(text::READOUT)
        .text_color(ink(theme, token))
        .child(marked(tag.label, query));
    let Some(list) = tag.list else {
        return label.into_any_element();
    };
    let offset = px(f32::from(space::S4));
    let boxed = div()
        .relative()
        .mr(offset)
        .mb(offset)
        .child(
            outline()
                .absolute()
                .top(offset)
                .left(offset)
                .right(px(-f32::from(space::S4)))
                .bottom(px(-f32::from(space::S4))),
        )
        .child(
            outline()
                .relative()
                .px(px(f32::from(space::S4)))
                .bg(ink(theme, Token::Deck))
                .child(label),
        );
    let id = SharedString::from(format!("stack-{ws}"));

    Tooltip::new(id, list, boxed, theme).into_any_element()
}

pub(crate) fn card(ws: &str, look: CardLook, marks: Marks, theme: &Theme) -> AnyElement {
    let group = SharedString::from(format!("workspace-card-{ws}"));
    let plate = look.plate;
    let plate_ink = look.plate_ink;
    let attaching = look.attaching;
    let tag = look.tag.clone().filter(|_| !marks.compact);
    let tag_ink = if look.focus {
        Token::FocusItem
    } else {
        Token::InkMuted
    };
    let query = look.query.clone();
    let body = if marks.compact {
        compact_body(ws, &look, &group, theme)
    } else {
        full_body(ws, look, &group, theme)
    };
    let face = div()
        .group(group)
        .flex()
        .flex_none()
        .w_full()
        .map(|face| {
            if marks.compact {
                face.items_center().h(px(f32::from(size::CARD_COMPACT)))
            } else {
                face.items_start()
                    .min_h(px(f32::from(size::CARD)))
                    .py(px(f32::from(space::S8)))
            }
        })
        .gap(px(f32::from(size::CARD_GAP)))
        .pl(px(f32::from(space::S12)))
        .pr(px(f32::from(size::CARD_GAP)))
        .map(|face| {
            if marks.selected {
                face.bg(ink(theme, Token::Selected))
            } else {
                face.bg(ink(theme, Token::Deck))
            }
        })
        .clickable_unless(marks.selected, theme)
        .map(|face| {
            let plate = StatePlate::new(theme, plate).recolored(theme, plate_ink);
            let plate = if attaching {
                plate.icon(Lucide::Ellipsis)
            } else {
                plate
            };
            if marks.compact {
                face.child(plate)
            } else {
                face.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .items_center()
                        .gap(px(f32::from(space::S4)))
                        .min_w(px(f32::from(size::CARD_LEAD)))
                        .child(plate)
                        .children(tag.map(|tag| tag_box(ws, tag, tag_ink, &query, theme))),
                )
            }
        })
        .child(body);
    let ring = marks.ringed.then(|| ink(theme, Token::Focus).into());

    ringed_field(face, ring).into_any_element()
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{
        Activity, Card, Claim, ContextUse, Face, HoldFace, HoldKind, Priority, Progress, Query,
        StateLook, StepList, Token,
    };
    use pretty_assertions::assert_eq;

    use super::{CardLook, Lucide, PlateState};

    #[test]
    fn a_stalled_item_draws_the_failed_plate_and_why() {
        let face = Face {
            state_look: StateLook {
                stuck: Some(Token::StatusRunning),
                ..StateLook::default()
            },
            ..Face::default()
        };
        let card = workspace("idle", "Idle", face);
        let cases = [("PR closed", "Stalled: PR closed"), ("", "Stalled")];

        for (why, expected) in cases {
            let look = CardLook::stalled(&card, why);

            assert_eq!(
                (
                    look.plate,
                    look.plate_ink,
                    look.detail.as_str(),
                    look.detail_ink
                ),
                (
                    PlateState::Stuck,
                    Some(Token::StatusRunning),
                    expected,
                    Token::StatusFailed
                )
            );
        }
    }

    #[test]
    fn a_focus_item_is_lime_and_marked_without_the_colour() {
        let card = workspace("idle", "Idle", Face::default());

        let look = CardLook::of(&card).focused();

        assert_eq!((look.focus, look.title_ink), (true, Token::FocusItem));

        let attaching = CardLook::attaching(&card).focused();

        assert_eq!(
            (attaching.focus, attaching.title_ink),
            (true, Token::InkMuted)
        );
    }

    fn workspace(group: &str, block: &str, face: Face) -> Card {
        Card {
            ws: "ws1".to_owned(),
            activity: Activity::Busy,
            claims: Vec::new(),
            iceboxed: false,
            blocked: false,
            review: false,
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
    fn a_logged_out_card_says_what_it_asks() {
        let face = |logged_out| Face {
            ask: Some("run /login".to_owned()),
            logged_out,
            ..Face::default()
        };
        let ask = |logged_out| CardLook::of(&workspace("paused", "waiting", face(logged_out))).ask;

        assert_eq!(
            (ask(false), ask(true)),
            (None, Some("run /login".to_owned()))
        );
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
            ("ws1", "Attaching to agent\u{2026}", PlateState::Idle, None)
        );
    }

    #[test]
    fn a_card_being_removed_says_so_and_nothing_else_of_its_state() {
        let card = Card {
            tasks: Some("2 left".to_owned()),
            ..workspace("working", "active", Face::default())
        };

        let look = CardLook::removing(&card);

        assert_eq!(
            (look.detail.as_str(), look.plate, look.tasks, look.attaching),
            ("Removing\u{2026}", PlateState::Removing, None, false)
        );
    }

    #[test]
    fn a_held_card_says_why_in_place_of_the_headline() {
        let look = working(Face {
            detail: Some("idle".to_owned()),
            hold: Some(HoldFace {
                kind: HoldKind::Gone,
                label: "blocker gone".to_owned(),
                why: "",
                waits: Vec::new(),
                thaws: "",
                since: None,
                thaw: true,
            }),
            ..Face::default()
        });

        assert_eq!(
            (look.detail.as_str(), look.hold),
            (
                "blocker gone",
                Some((Lucide::TriangleAlert, Token::StatusFailed))
            )
        );
    }

    fn claim(repo: &str, pr: Option<u64>, stack: &[u64]) -> Claim {
        Claim {
            repo: repo.to_owned(),
            branch: None,
            pr,
            stack: stack.to_vec(),
            ci: None,
            failing: Vec::new(),
            jobs: None,
            job_list: Vec::new(),
        }
    }

    #[test]
    fn a_card_names_its_repos_and_boxes_the_ticket_or_first_pr() {
        let cases = [
            (None, vec![], None, None),
            (None, vec![claim("app", None, &[])], Some("app"), None),
            (
                None,
                vec![claim("app", Some(7), &[])],
                Some("app #7"),
                Some(("#7", None)),
            ),
            (
                Some("#1"),
                vec![claim("app", Some(8), &[7, 8])],
                Some("app #7 #8"),
                Some(("#1", Some("#1\napp #7 \u{b7} 1 of 2\napp #8 \u{b7} 2 of 2"))),
            ),
            (
                None,
                vec![claim("app", Some(7), &[]), claim("web", Some(3), &[])],
                Some("app #7 \u{b7} web #3"),
                Some(("#7", Some("app #7\nweb #3"))),
            ),
        ];
        for (item, claims, repos, tag) in cases {
            let face = Face {
                item: item.map(str::to_owned),
                ..Face::default()
            };
            let card = Card {
                claims,
                ..workspace("working", "active", face)
            };
            let look = CardLook::of(&card);
            let boxed = look
                .tag
                .as_ref()
                .map(|tag| (tag.label.as_str(), tag.list.as_deref()));

            assert_eq!((look.repos.as_deref(), boxed), (repos, tag));
        }
    }

    #[test]
    fn a_search_names_the_branch_or_workspace_only_when_no_line_shows_it() {
        let card = Card {
            claims: vec![Claim {
                branch: Some("topic/rail".to_owned()),
                ..claim("app", None, &[])
            }],
            ..workspace(
                "working",
                "active",
                Face {
                    title: Some("Add search".to_owned()),
                    ..Face::default()
                },
            )
        };
        let cases = [
            ("", None),
            ("search app", None),
            ("rail", Some("branch topic/rail")),
            ("search ws1", Some("workspace ws1")),
        ];
        for (typed, expect) in cases {
            let look = CardLook::of(&card).searched(&card, &Query::new(typed), false);

            assert_eq!(look.elsewhere.as_deref(), expect, "{typed:?}");
        }
        let compact = [("search", None), ("rail", Some("branch topic/rail"))];
        let ticketed = Card {
            face: Face {
                item: Some("ENG-1".to_owned()),
                ..card.face.clone()
            },
            ..card.clone()
        };
        for (typed, expect) in compact {
            let look = CardLook::of(&card).searched(&card, &Query::new(typed), true);

            assert_eq!(look.elsewhere.as_deref(), expect, "compact {typed:?}");
        }
        let look = CardLook::of(&ticketed).searched(&ticketed, &Query::new("search"), true);
        assert_eq!(look.elsewhere.as_deref(), Some("title Add search"));
    }

    #[test]
    fn a_card_words_the_icebox_hint_only_when_the_server_sends_days() {
        let card = |idle_days| {
            workspace(
                "idle",
                "waiting",
                Face {
                    idle_days,
                    ..Face::default()
                },
            )
        };
        let cases = [
            (None, None),
            (Some(1), Some("Drafts idle 1 day. Icebox it?")),
            (Some(21), Some("Drafts idle 21 days. Icebox it?")),
        ];

        for (days, want) in cases {
            assert_eq!(CardLook::of(&card(days)).idle.as_deref(), want, "{days:?}");
        }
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
    fn a_step_list_takes_the_place_of_the_stage_bar() {
        let steps = StepList {
            done: 1,
            total: 2,
            rows: Vec::new(),
        };
        let progress = Progress {
            cells: vec!["done".to_owned()],
            current: "plan".to_owned(),
            mergeable: false,
            closed: false,
        };
        for (steps, barred) in [(None, true), (Some(steps), false)] {
            let look = working(Face {
                progress: Some(progress.clone()),
                steps: steps.clone(),
                ..Face::default()
            });

            assert_eq!((look.bar.is_empty(), look.steps), (!barred, steps));
        }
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
                item: Some("#1".to_owned()),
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
    fn a_card_without_a_ticket_has_no_priority_mark() {
        for (item, marked) in [(Some("#1"), true), (None, false)] {
            let look = working(Face {
                item: item.map(str::to_owned),
                priority: Some(Priority {
                    name: "normal".to_owned(),
                    icon: String::new(),
                }),
                ..Face::default()
            });

            assert_eq!(look.priority.is_some(), marked, "{item:?}");
        }
    }

    #[test]
    fn the_title_drops_control_characters_and_falls_back_to_the_workspace() {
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
            // Under a decorator's group the block is not a state one.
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
        // (context used, errors in the last turn, detail line, ink)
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
    fn a_card_that_is_not_working_writes_the_same_inks_in_every_group() {
        for group in ["ci-failing", "plan-to-approve", "waiting-on-others", "idle"] {
            let face = Face {
                detail: Some("headline".to_owned()),
                errors: 3,
                ..Face::default()
            };
            let look = CardLook::of(&workspace(group, "active", face));

            assert_eq!(
                (look.title_ink, look.detail.as_str(), look.detail_ink),
                (Token::Ink, "headline", Token::InkMuted),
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
