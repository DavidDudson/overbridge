//! The Reviews sidebar: the PR list as cards in folding sections, then the review workspaces no listed PR names.

use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div,
    px, rgb,
};
use ob_gui_api::control_ids::{
    ControlId, PRS_CI, PRS_OPEN, PRS_REFRESH, PRS_SILENCE, PRS_STACK, PRS_WORKSPACE, REVIEW_CARD,
    REVIEW_SORT, WORKSPACE_GROUP_FOLD,
};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Card, CiMark, HeaderChecks, Row, Theme, Token};
use ob_gui_views::{PrCard, ReviewBucket, ReviewSection, RowChoice, Stage, Standing, ViewLine};
use ob_state::REVIEWS;

use super::popover_glue::feed;
use super::{Shell, header_row, reviews_host};
use crate::ci_view;
use crate::click_log::Press as _;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::view_header::{Control, ViewHeader, button_width};
use crate::fonts::Typeset as _;
use crate::lines_view;
use crate::overlays::context_menu::{ContextMenu, Entry, Item};
use crate::overlays::popover::{Input, Target};
use crate::overlays::surface;
use crate::screens::{SCREENS, Screen};
use crate::state_plate::{PlateState, StatePlate};
use crate::status_bar::epoch_ms;
use crate::tabs::Tab;
use crate::workspace_card::{CardLook, Marks};
use crate::workspace_list::{self, Head};

const HEADER: &str = "review-view";
const OTHER: &str = "Other reviews";

const fn plate_of(standing: Standing) -> PlateState {
    match standing {
        Standing::Asked(ReviewBucket::Ready) | Standing::Yours(Stage::Ready) => PlateState::Ready,
        Standing::Asked(ReviewBucket::Reading) => PlateState::BurningTokens,
        Standing::Asked(ReviewBucket::Author) | Standing::Yours(Stage::Review | Stage::Queued) => {
            PlateState::WaitingOnOthers
        }
        Standing::Asked(ReviewBucket::Silenced) => PlateState::Paused,
        Standing::Yours(Stage::Conflict) => PlateState::Conflict,
        Standing::Yours(Stage::Failing) => PlateState::CiFailing,
        Standing::Yours(Stage::Changes | Stage::Behind) => PlateState::Changes,
        Standing::Yours(Stage::Draft) => PlateState::Idle,
        Standing::Yours(Stage::Running) => PlateState::WaitingOnCi,
        Standing::Yours(Stage::Merged) => PlateState::Done,
    }
}

/// Where the list draws the card or folded head under the cursor, counting from its first child.
fn cursor_at(sections: &[ReviewSection]) -> Option<usize> {
    sections
        .iter()
        .flat_map(|section| {
            std::iter::once(section.ringed).chain(section.cards.iter().map(|card| card.selected))
        })
        .position(|on| on)
}

/// Scrolls the list to its cursor.
pub(super) fn reveal(this: &Shell) {
    let prs = this.tabs.prs();
    if let Some(at) = cursor_at(&prs.cards()) {
        let noticed = !prs.notices().is_empty();
        this.scrolls
            .panes
            .reviews
            .scroll_to_item(at.saturating_add(usize::from(noticed)));
    }
}

/// Scrolls the list to the workspace cursor: its PR card, else its card under "Other reviews".
pub(super) fn reveal_workspace(this: &Shell) {
    let prs = this.tabs.prs();
    let Some(ws) = this.controller.workspaces().selected().map(|card| &card.ws) else {
        return;
    };
    let rows: Vec<Option<String>> = prs
        .cards()
        .into_iter()
        .flat_map(|section| {
            std::iter::once(None).chain(section.cards.into_iter().map(|card| card.workspace))
        })
        .collect();
    let at = rows
        .iter()
        .position(|row| row.as_ref() == Some(ws))
        .or_else(|| {
            let unlisted = unlisted(this);
            this.controller
                .workspaces()
                .shown()
                .filter(|card| unlisted.iter().any(|other| other.ws == card.ws))
                .position(|card| &card.ws == ws)
                // past the "Other reviews" head
                .map(|below| rows.len().saturating_add(below).saturating_add(1))
        });
    if let Some(at) = at {
        let noticed = !prs.notices().is_empty();
        this.scrolls
            .panes
            .reviews
            .scroll_to_item(at.saturating_add(usize::from(noticed)));
    }
}

/// The review workspaces no PR asked of you names.
pub(super) fn unlisted(this: &Shell) -> Vec<&Card> {
    let listed = this.tabs.prs().listed_workspaces();
    this.controller
        .workspaces()
        .cards()
        .iter()
        .filter(|card| card.review && !listed.contains(card.ws.as_str()))
        .collect()
}

fn paint(theme: &Theme, token: Token) -> gpui::Rgba {
    rgb(theme.color(token).hex())
}

fn view_row(this: &Shell, width: f32, cx: &Context<'_, Shell>) -> gpui::Div {
    let prs = this.tabs.prs();
    let label = format!("Sorted {}", prs.sort().label());
    let shell = cx.weak_entity();
    let item = Item::new(label.clone()).on_press(REVIEW_SORT, move |_, cx| {
        let _gone = shell.update(cx, |shell, cx| {
            shell.tabs.prs_mut().next_sort();
            cx.notify();
        });
    });
    let button = Button::new("review-sort", label.clone(), &this.launched.theme)
        .in_bar()
        .variant(Variant::Ghost)
        .on_press(
            REVIEW_SORT,
            cx.listener(|shell, _: &ClickEvent, _, cx| {
                shell.tabs.prs_mut().next_sort();
                cx.notify();
            }),
        );
    let sort = Control {
        width: button_width(&label),
        inline: button.into_any_element(),
        entries: vec![Entry::Item(item)],
    };
    let header = ViewHeader {
        controls: vec![sort],
        menu: Vec::new(),
        hint: None,
        keep_hint: false,
        end: Vec::new(),
    };

    header.draw(&this.launched.theme, width, |entries| {
        header_row::more(this, HEADER, entries, cx)
    })
}

const fn choice_control(choice: RowChoice) -> ControlId {
    match choice {
        RowChoice::Workspace | RowChoice::Home => PRS_WORKSPACE,
        RowChoice::Act(act) => reviews_host::row_control(act),
        RowChoice::Silence | RowChoice::Unsilence => PRS_SILENCE,
        RowChoice::Stack => PRS_STACK,
        RowChoice::Open => PRS_OPEN,
        RowChoice::Refresh => PRS_REFRESH,
    }
}

fn menu(
    this: &Shell,
    card: &PrCard,
    pointer: &workspace_list::Pointer,
    cx: &Context<'_, Shell>,
) -> Vec<Entry> {
    let mut entries = vec![Entry::Header(SharedString::from(card.reference.clone()))];
    for choice in this.tabs.prs().choices(&card.url) {
        let shell = cx.weak_entity();
        let url = card.url.clone();
        let item = Item::new(choice.label()).on_press(choice_control(choice), move |window, cx| {
            let (shell, url) = (shell.clone(), url.clone());
            // The menu gives the keyboard back as it closes, so act after that.
            window.defer(cx, move |window, cx| {
                let _gone = shell.update(cx, |shell, cx| choose(shell, &url, choice, window, cx));
            });
        });
        entries.push(Entry::Item(item));
    }
    if let Some(workspace) = workspace_of(this, card) {
        entries.push(Entry::Separator);
        entries.extend(workspace_list::menu(workspace, pointer));
    }

    entries
}

fn choose(
    shell: &mut Shell,
    url: &str,
    choice: RowChoice,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    shell.tabs.prs_mut().choose(url, choice);
    reviews_host::follow_list(shell, cx);
    if let Some(goto) = shell.tabs.take_open() {
        shell.follow(goto, window, cx);
    }
    cx.notify();
}

/// Selects the PR and shows its change, from a review workspace's pane too.
fn pick(shell: &mut Shell, url: &str, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.tabs.prs_mut().select(url);
    if !shell.open_tab().is_some_and(Tab::lists_prs)
        && let Some(screen) = SCREENS.iter().find(|row| row.screen == Screen::Reviews)
    {
        shell.show_screen(screen, window, cx);
    }
    reveal(shell);
    cx.notify();
}

fn workspace_of<'shell>(this: &'shell Shell, card: &PrCard) -> Option<&'shell Card> {
    let ws = card.workspace.as_deref()?;
    this.controller
        .workspaces()
        .cards()
        .iter()
        .find(|card| card.ws == ws)
}

/// Whether the keyboard's cursor is on the card: the PR list's, else the workspace list's.
fn ringed(this: &Shell, card: &PrCard, (keyboard, list_keyboard): (bool, bool)) -> bool {
    if this.open_tab().is_some_and(Tab::lists_prs) {
        return keyboard && card.selected;
    }
    let under = this.controller.workspaces().selected();

    list_keyboard
        && card.workspace.is_some()
        && card.workspace.as_deref() == under.map(|under| under.ws.as_str())
}

/// A sidebar card: its plate, then what it says.
pub(super) fn card_face(
    theme: &Theme,
    (plate, plate_ink): (PlateState, Option<Token>),
    (indent, selected): (f32, bool),
    body: gpui::Div,
) -> gpui::Div {
    div()
        .flex()
        .items_start()
        .w_full()
        .min_h(px(f32::from(size::CARD)))
        .py(px(f32::from(space::S8)))
        .gap(px(f32::from(size::CARD_GAP)))
        .pl(px(f32::from(space::S12) * (indent + 1.0)))
        .pr(px(f32::from(size::CARD_GAP)))
        .bg(paint(
            theme,
            if selected {
                Token::Selected
            } else {
                Token::Deck
            },
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .items_center()
                .min_w(px(f32::from(size::CARD_LEAD)))
                .child(StatePlate::new(theme, plate).recolored(theme, plate_ink)),
        )
        .child(body)
}

fn pr_card(
    this: &Shell,
    card: &PrCard,
    (keyboard, list_keyboard): (bool, bool),
    pointer: &workspace_list::Pointer,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let theme = &this.launched.theme;
    let selected = match this.open_tab() {
        Some(Tab::Prs | Tab::Mine) => card.selected,
        _ => {
            card.workspace.is_some()
                && card.workspace.as_deref() == this.controller.workspaces().focused()
        }
    };
    let ringed = ringed(this, card, (keyboard, list_keyboard));
    let agent = workspace_of(this, card).map(CardLook::of);
    let plate = agent
        .as_ref()
        .map_or_else(|| plate_of(card.standing), CardLook::plate);
    let indent = u16::try_from(card.depth).map_or(0.0, f32::from);
    let line = |spans| {
        lines_view::bare(
            &ViewLine {
                spans,
                selected: false,
            },
            theme,
        )
    };
    let body = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(line(card.head.clone()))
        .child(
            div()
                .typeset(text::CAPTION)
                .text_color(paint(theme, Token::InkMuted))
                .child(card.reference.clone()),
        )
        .children(agent.as_ref().map(|look| {
            let (detail, ink) = look.headline();
            div()
                .truncate()
                .typeset(text::CAPTION)
                .text_color(paint(theme, ink))
                .child(detail.to_owned())
        }))
        .child(line(card.facts.clone()).typeset(text::CAPTION))
        .children(card.checks.as_ref().map(|checks| {
            let mark = CiMark {
                cut: card.checks_cut,
                ..CiMark::of_checks(checks)
            };

            ci(this, &card.url, (checks, mark), cx)
        }))
        .children(
            card.change
                .iter()
                .map(|row| lines_view::bare(row, theme).typeset(text::CAPTION)),
        );
    let face =
        card_face(theme, (plate, None), (indent, selected), body).clickable_unless(selected, theme);
    let url = card.url.clone();
    let row = div()
        .id(SharedString::from(format!("pr-{}", card.url)))
        .debug_selector({
            let reference = card.reference.clone();
            move || format!("pr-{reference}")
        })
        .flex_none()
        .on_press(
            REVIEW_CARD,
            cx.listener(move |shell, _: &ClickEvent, window, cx| pick(shell, &url, window, cx)),
        )
        .child(workspace_list::ring(face, ringed, theme));
    let id = SharedString::from(format!("pr-menu-{}", card.url));

    ContextMenu::new(id, row, menu(this, card, pointer, cx), theme).into_any_element()
}

/// Points each PR of yours at the workspace on it, while its screen is open.
pub(super) fn sync_yours(this: &mut Shell) {
    let mine = this.open_tab() == Some(Tab::Mine);
    this.tabs.prs_mut().show_yours(mine);
    if !mine {
        return;
    }
    let homes = this
        .controller
        .workspaces()
        .cards()
        .iter()
        .filter(|card| !card.review)
        .flat_map(|card| {
            card.claims.iter().flat_map(move |claim| {
                claim
                    .stack
                    .iter()
                    .copied()
                    .chain(claim.pr)
                    .map(move |pr| ((claim.repo.clone(), pr), card.ws.clone()))
            })
        })
        .collect();
    this.tabs.prs_mut().set_homes(homes);
}

/// A PR's CI mark, with its job graph in a popover.
fn ci(
    this: &Shell,
    url: &str,
    (checks, summary): (&HeaderChecks, CiMark),
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let theme = &this.launched.theme;
    let target = Target::PrChecks(url.to_owned());
    let open = this.menus.popover.open() == Some(&target);
    let hovered = target.clone();
    let pressed = target;
    let mark = div()
        .id(SharedString::from(format!("pr-ci-{url}")))
        .flex()
        .on_hover(cx.listener(move |shell, entered: &bool, _, cx| {
            feed(shell, Input::Over(hovered.clone(), *entered), cx);
        }))
        .on_press(
            PRS_CI,
            cx.listener(move |shell, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                feed(shell, Input::Press(pressed.clone()), cx);
                cx.notify();
            }),
        )
        .clickable(theme)
        .child(ci_view::mark(summary, theme));
    let graph = open.then(|| {
        let panel = surface(div(), theme, radius::POPUP)
            .p(px(f32::from(space::S12)))
            .w(px(
                f32::from(space::S12).mul_add(2.0, ci_view::mini_width(&checks.jobs))
            ))
            .on_mouse_down_out(cx.listener(|shell, _, _, cx| {
                feed(shell, Input::PressedOutside, cx);
                cx.notify();
            }))
            .child(ci_view::mini_graph(&checks.jobs, epoch_ms(), theme));

        div()
            .size_0()
            .child(deferred(anchored().snap_to_window().child(panel)))
    });

    div()
        .flex()
        .items_end()
        .child(mark)
        .children(graph)
        .into_any_element()
}

pub(super) fn section_head(
    this: &Shell,
    head: &Head<'_>,
    press: impl Fn(&mut Shell) + 'static,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let face = workspace_list::head(head, &this.launched.theme).on_press(
        WORKSPACE_GROUP_FOLD,
        cx.listener(move |shell, _: &ClickEvent, _, cx| {
            press(shell);
            cx.notify();
        }),
    );

    workspace_list::ring(face, head.ringed, &this.launched.theme)
        .flex_none()
        .into_any_element()
}

/// The review workspaces no listed PR names, under their own head.
fn others(
    this: &Shell,
    keyboard: bool,
    pointer: &workspace_list::Pointer,
    cx: &Context<'_, Shell>,
) -> Vec<AnyElement> {
    let unlisted = unlisted(this);
    let workspaces = this.controller.workspaces();
    let open = workspaces
        .rows()
        .iter()
        .any(|row| matches!(row, Row::Head { block, open: true, .. } if *block == REVIEWS));
    let shown: Vec<&Card> = workspaces
        .shown()
        .filter(|card| unlisted.iter().any(|other| other.ws == card.ws))
        .collect();
    if shown.is_empty() {
        return Vec::new();
    }
    let searching = !workspaces.query().is_empty();
    let head = Head {
        block: OTHER,
        name: OTHER.to_owned(),
        ink: None,
        open: open || searching,
        count: shown.len(),
        ringed: false,
        badges: Vec::new(),
        icon: Some(PlateState::Idle),
    };
    let selected = workspaces.selected().map(|card| card.ws.as_str());
    let mut out = vec![section_head(
        this,
        &head,
        |shell| shell.controller.toggle_block(REVIEWS),
        cx,
    )];
    out.extend(shown.into_iter().filter(|_| head.open).map(|card| {
        let marks = Marks {
            selected: workspaces.focused() == Some(card.ws.as_str()),
            ringed: keyboard && selected == Some(card.ws.as_str()),
            compact: false,
        };
        let look = CardLook::of(card).searched(card, workspaces.query(), false);
        let peeked = this.peeked(keyboard) == Some(card.ws.as_str());

        workspace_list::card_row(card, (look, marks), peeked, &this.launched.theme, pointer)
            .into_any_element()
    }));

    out
}

pub(super) fn body(
    this: &Shell,
    width: f32,
    pointer: &workspace_list::Pointer,
    window: &Window,
    cx: &Context<'_, Shell>,
) -> gpui::Div {
    let prs = this.tabs.prs();
    let keyboard =
        this.window.focus.is_focused(window) && this.open_tab().is_some_and(Tab::lists_prs);
    let notices = prs.notices();
    let notices = (!notices.is_empty())
        .then(|| lines_view::listed_wrapping(&notices, &this.launched.theme).into_any_element());
    let mut rows: Vec<AnyElement> = notices.into_iter().collect();
    let list_keyboard =
        this.list_has_keyboard(window) && !this.open_tab().is_some_and(Tab::lists_prs);
    for section in prs.cards() {
        let standing = section.standing;
        let head = Head {
            block: standing.title(),
            name: standing.title().to_owned(),
            ink: None,
            open: section.open,
            count: section.count,
            ringed: section.ringed && keyboard,
            badges: Vec::new(),
            icon: Some(plate_of(standing)),
        };
        rows.push(section_head(
            this,
            &head,
            move |shell| shell.tabs.prs_mut().toggle_section(standing),
            cx,
        ));
        rows.extend(
            section
                .cards
                .iter()
                .map(|card| pr_card(this, card, (keyboard, list_keyboard), pointer, cx)),
        );
    }
    if !prs.yours() {
        rows.extend(others(this, list_keyboard, pointer, cx));
    }

    div()
        .size_full()
        .flex()
        .flex_col()
        .children((!prs.yours()).then(|| div().flex_none().child(view_row(this, width, cx))))
        .child(
            div()
                .id("review-list")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&this.scrolls.panes.reviews)
                .children(rows),
        )
        .children(reviews_host::row_buttons(this, cx))
}

#[cfg(test)]
mod tests {
    use ob_gui_views::{ReviewBucket, ReviewSection, Standing};
    use pretty_assertions::assert_eq;

    use super::cursor_at;

    #[test]
    fn the_cursor_counts_heads_and_cards_above_it() {
        let section = |ringed| ReviewSection {
            standing: Standing::Asked(ReviewBucket::Silenced),
            count: 1,
            open: false,
            ringed,
            cards: Vec::new(),
        };

        assert_eq!(cursor_at(&[section(false), section(true)]), Some(1));
        assert_eq!(cursor_at(&[section(false)]), None);
    }
}
