//! The window glue of both reviews: the chunk pane over a tab and the Reviews screen.

use crate::actions::DOWN;
use crate::click_log::Press as _;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::controls::view_header::{Control, ViewHeader, button_width};
use crate::daemon::Daemon;
use crate::empty_state;
use crate::full_diff::{self, read_label};
use crate::layout::{diff_files, layout};
use crate::lines_view;
use crate::overlays::context_menu::{Entry, Item};
use crate::overlays::dialog::Dialog as ConfirmDialog;
use crate::review_diff::{DiffJob, Post, ReadDiffs, ReviewDiff};
use crate::review_host::{self, ReviewHost};
use crate::tabs::Tab;
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, Div, IntoElement as _, ScrollHandle,
    SharedString, Window, div, px,
};
use gpui::{
    InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
};
use ob_gui_api::control_ids::{
    ControlId, DIFF_CARD_COMMENT, DIFF_CARD_DISCARD, DIFF_CARD_EDIT, DIFF_CARD_TOGGLE, PRS_AUTO,
    PRS_MERGE, PRS_NO_AUTO, PRS_READY, PRS_RERUN, PRS_UPDATE, PRS_WAKE, PRS_WATCH, REVIEW_ASK,
    REVIEW_ASK_CANCEL, REVIEW_ASK_SAVE, REVIEW_CONFIRM_WRITE, REVIEW_FULL_DIFF, REVIEW_SPAN,
};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Key, KeyOutcome, Pane as _, Size, Token};
use ob_gui_diff::{Card, CardAct, CardId};
use ob_gui_diff_gpui::{OnPick, Pick};
use ob_gui_views::{ActionCall, PrAction, PrKind, RowAct, ViewLine, refresh_outcome};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use super::diff_open;
use super::finish_bar::finish_bar;
use super::review_brief::review_brief;
use super::{
    ASK_BENEATH, Overlay, REMOVAL_LIMIT, Shell, diff_header, header_host, header_row, review_agent,
    review_sidebar,
};

const REVIEW_HEADER: &str = "review";
/// A full list read from GitHub takes several queries.
const REFRESH_LIMIT: Duration = Duration::from_secs(60);

/// What the reviews keep in the window.
pub(super) struct ReviewsHost {
    pub(super) pane: ReviewHost,
    pub(super) diff: ReviewDiff,
    pub(super) brief_scroll: ScrollHandle,
    held_scroll: ScrollHandle,
    pub(super) brief_folded: bool,
    pub(super) bar_scroll: ScrollHandle,
    pub(super) agent: review_agent::ReviewAgent,
}

impl ReviewsHost {
    /// `kept` is where the viewed marks are saved; none keeps them until the window closes.
    pub(super) fn new(root: PathBuf, daemon: Option<Daemon>, kept: Option<PathBuf>) -> Self {
        let pane = ReviewHost::new(root, daemon);
        let (pane, diff) = match kept {
            Some(kept) => (pane.keeping(kept.clone()), ReviewDiff::keeping(kept)),
            None => (pane, ReviewDiff::default()),
        };
        Self {
            pane,
            diff,
            brief_scroll: ScrollHandle::new(),
            held_scroll: ScrollHandle::new(),
            brief_folded: false,
            bar_scroll: ScrollHandle::new(),
            agent: review_agent::ReviewAgent::default(),
        }
    }
}

fn finish_review(this: &mut Shell, done: review_host::Done, cx: &mut Context<'_, Shell>) {
    for next in this.reviews.pane.finish(done) {
        run_review_job(next, cx);
    }
    cx.notify();
}

pub(super) fn toggle_review(this: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    this.layers.overlay = if this.layers.overlay == Overlay::Review {
        Overlay::None
    } else {
        Overlay::Review
    };
    if this.layers.overlay == Overlay::Review {
        window.focus(&this.window.focus, cx);
        run_review_job(this.reviews.pane.reader(), cx);
    } else {
        this.focus_tab(window, cx);
    }
}

fn run_review_job(job: review_host::Job, cx: &Context<'_, Shell>) {
    cx.spawn(async move |this, cx| {
        let done = cx
            .background_executor()
            .spawn(async move { job.run() })
            .await;
        this.update(cx, |shell, cx| finish_review(shell, done, cx))
            .unwrap_or_default();
    })
    .detach();
}

/// True when the pane used it.
pub(super) fn review_key(
    this: &mut Shell,
    key: &Key,
    text: Option<&str>,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    measure_review(this);
    let (outcome, jobs) = this.reviews.pane.key(key, text);
    for job in jobs {
        run_review_job(job, cx);
    }
    if outcome == KeyOutcome::Ignored && key.name == "q" {
        toggle_review(this, window, cx);
        return true;
    }

    outcome == KeyOutcome::Consumed
}

/// The head and the note stay in view; the body scrolls between them.
/// Tells the pane how much of the chunk the last frame drew whole.
fn measure_review(this: &mut Shell) {
    let (clip, body) = &this.reviews.pane.drawn;
    let end = clip.bounds().bottom();
    let shown = (0..)
        .map_while(|line| body.bounds_for_item(line))
        .take_while(|line| line.bottom() <= end)
        .count();
    if body.bounds_for_item(0).is_some() {
        this.reviews.pane.shown(shown.max(1));
    }
}

pub(super) fn review_chunk_area(
    this: &mut Shell,
    window: &Window,
    cx: &Context<'_, Shell>,
) -> Option<AnyElement> {
    let line = f32::from(text::LABEL.line_height);
    let height = u32::from(window.viewport_size().height);
    let rows = height.checked_div(u32::from(text::LABEL.line_height));
    this.reviews.pane.resize(rows.unwrap_or(height));
    let parts = this.reviews.pane.chunk()?;
    let wheel = cx.listener(move |shell, event: &gpui::ScrollEvent, _, cx| {
        let pixels = f32::from(event.delta.pixel_delta(px(line)).y);
        measure_review(shell);
        shell.reviews.pane.wheel(pixels, line);
        cx.notify();
    });
    let part = |rows: &[ViewLine]| lines_view::listed_wrapping(rows, &this.launched.theme);
    Some(
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(part(&parts.head))
            .child(
                div()
                    .id("review-chunk")
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .track_scroll(&this.reviews.pane.drawn.0)
                    .on_scroll(wheel)
                    .child(
                        part(&parts.body)
                            .id("review-body")
                            .track_scroll(&this.reviews.pane.drawn.1),
                    ),
            )
            .child(part(&parts.foot))
            .into_any_element(),
    )
}

pub(super) fn reveal_review(this: &mut Shell) {
    if let Some(brief) = this
        .tabs
        .held()
        .brief(crate::providers::PROVIDERS.vocabulary())
        && let Some(at) = brief.changes.iter().position(|row| row.selected)
    {
        this.reviews.brief_folded = false;
        // past the head, the lines and the key changes' title
        let above = brief.lines.len().saturating_add(2);
        this.reviews
            .brief_scroll
            .scroll_to_item(above.saturating_add(at));
    }
    let listed = this.tabs.held().listed();
    if let Some(at) = listed
        .iter()
        .position(|item| item.lines.iter().any(|line| line.selected))
    {
        this.reviews.held_scroll.scroll_to_item(at);
    }
    review_sidebar::reveal(this);
}

pub(super) fn review_diff_key(this: &mut Shell, key: &Key, cx: &Context<'_, Shell>) -> bool {
    let (used, copied) = this.reviews.diff.route(key, this.tabs.held());
    if let Some(text) = copied {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
    if let Some((from, call)) = this.tabs.take_call() {
        this.post_tab_call(from, call, cx);
    }
    if used {
        reveal_review(this);
    }
    used
}

/// Points the held pane at what the diff shows.
fn place_held(this: &mut Shell, full: bool) {
    let beside = !this.tabs.review_targets().is_empty();
    let place = (beside || full)
        .then(|| this.reviews.diff.place())
        .flatten();
    this.tabs.held().look_at(place);
    let shown = this.tabs.held().model().cloned();
    let spot = shown
        .filter(|_| beside && !full)
        .and_then(|review| this.reviews.diff.spot(&review));
    this.tabs.held().comment_at(spot);
    count_pending(this);
}

/// Tells Finish how many pending comments its submit would carry.
fn count_pending(this: &mut Shell) {
    let pending = this.tabs.held().model().map_or(0, |review| {
        this.reviews.diff.pending_comments(&review.slug, review.pr)
    });
    this.tabs.held().pending_comments(pending);
}

pub(super) fn reviews_area(
    this: &mut Shell,
    window: &Window,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let agent = review_agent::place(this, window, cx);
    let main = review_column(this, window, cx);
    review_agent::beside(this, agent, main, window, cx)
}

fn review_column(this: &mut Shell, window: &Window, cx: &Context<'_, Shell>) -> AnyElement {
    if let Some(job) = this.reviews.diff.want(this.tabs.review_targets()) {
        load_review_diff(this, job, cx);
    }
    if let Some(view) = this.tabs.want_held() {
        this.read_view(view, cx);
    }
    this.reviews.diff.sync(this.tabs.held());
    let full = this.reviews.diff.full();
    let diff_shown = !this.tabs.review_targets().is_empty() || full;
    place_held(this, full);
    if this.tabs.prs().no_reviews() && review_sidebar::unlisted(this).is_empty() {
        return empty_state::no_reviews(&this.launched.theme).into_any_element();
    }
    let ask = ask_box(this, cx);
    // the answer lands under the header's fold
    if this.tabs.asking() {
        this.reviews.brief_folded = false;
    }
    if full {
        let asking = this.tabs.asking();
        return div()
            .size_full()
            .flex()
            .flex_col()
            .children(review_brief(this, cx))
            .child(review_diff_area(this, window, "Close", cx))
            .children(finish_bar(this, cx))
            .children(ask.filter(|_| asking).map(|ask| {
                // the height the diff is sized around; a longer draft keeps its end in view
                div()
                    .h(px(f32::from(ASK_BENEATH)))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .justify_end()
                    .overflow_hidden()
                    .child(ask)
            }))
            .into_any_element();
    }
    let diff = if diff_shown {
        review_diff_area(this, window, "Full diff", cx)
    } else {
        held_list(this, cx)
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .children(review_brief(this, cx))
        .child(div().flex_1().min_h_0().flex().flex_col().child(diff))
        .children(finish_bar(this, cx))
        .children(ask)
        .into_any_element()
}

pub(super) const fn row_control(act: RowAct) -> ControlId {
    match act {
        RowAct::Pr(PrAction::Merge) => PRS_MERGE,
        RowAct::Pr(PrAction::Ready) => PRS_READY,
        RowAct::Pr(PrAction::Update) => PRS_UPDATE,
        RowAct::Pr(PrAction::Rerun) => PRS_RERUN,
        RowAct::Pr(PrAction::Auto) => PRS_AUTO,
        RowAct::Pr(PrAction::NoAuto) => PRS_NO_AUTO,
        RowAct::Watch => PRS_WATCH,
        RowAct::Wake => PRS_WAKE,
    }
}

/// What the selected row's PR takes, as buttons under the list.
pub(super) fn row_buttons(this: &Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    // the buttons name no PR, so they show only while the list's cursor is the card highlighted
    if !this.open_tab().is_some_and(Tab::lists_prs) {
        return None;
    }
    let (reference, offers) = this.tabs.prs().row_offers()?;
    let armed = header_host::row_armed(this, &reference);
    let buttons = offers.into_iter().map(|act| {
        let label = if armed && act == RowAct::Pr(PrAction::Merge) {
            "Press again to merge"
        } else {
            act.label()
        };

        Button::new(row_control(act).as_str(), label, &this.launched.theme)
            .in_bar()
            .variant(Variant::Ghost)
            .on_single_press(
                row_control(act),
                cx.listener(move |shell, _: &ClickEvent, _, cx| {
                    shell.tabs.prs_mut().press(act);
                    follow_list(shell, cx);
                    cx.notify();
                }),
            )
    });

    Some(
        div()
            .id("pr-row-actions")
            .flex_none()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(f32::from(space::S4)))
            .p(px(f32::from(space::S8)))
            .border_t_1()
            .border_color(paint(&this.launched.theme, Some(Token::Line)))
            .children(buttons)
            .into_any_element(),
    )
}

/// The box under the review list that asks the agent about the change in view.
fn ask_box(this: &mut Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let asking = this.tabs.asking();
    let line = this.tabs.held().ask_line()?;
    let place = this.tabs.held().ask_place();
    let lines: Vec<ViewLine> = place
        .map(|place| ViewLine::plain(place, Token::InkMuted))
        .into_iter()
        .chain([line])
        .collect();

    let buttons = asking.then(|| {
        let button = |id: &'static str, label: &'static str, control, key: &'static str| {
            Button::new(id, label, &this.launched.theme)
                .in_bar()
                .variant(Variant::Ghost)
                .on_press(
                    control,
                    cx.listener(move |shell, _: &ClickEvent, _, cx| write_box(shell, key, cx)),
                )
        };
        div()
            .flex()
            .flex_row()
            .flex_none()
            .child(button("review-ask-save", "Save", REVIEW_ASK_SAVE, "enter"))
            .child(button(
                "review-ask-cancel",
                "Cancel",
                REVIEW_ASK_CANCEL,
                "escape",
            ))
    });
    let typed = lines_view::listed_wrapping(&lines, &this.launched.theme)
        .id("review-ask")
        .flex_none()
        .border_1()
        .border_color(paint(
            &this.launched.theme,
            Some(if asking { Token::Focus } else { Token::Line }),
        ))
        .clickable(&this.launched.theme)
        .on_press(
            REVIEW_ASK,
            cx.listener(|shell, _: &ClickEvent, _, cx| {
                shell.tabs.held().ask();
                cx.notify();
            }),
        );

    Some(
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(typed)
            .children(buttons)
            .into_any_element(),
    )
}

/// What Enter and Escape do in the box, for the mouse.
fn write_box(this: &mut Shell, key: &str, cx: &Context<'_, Shell>) {
    this.tabs.held().write(key, None);
    post_tab_calls(this, cx);
}

fn post_tab_calls(this: &mut Shell, cx: &Context<'_, Shell>) {
    while let Some((from, call)) = this.tabs.take_call() {
        this.post_tab_call(from, call, cx);
    }
}

/// Holds the findings and comments while no diff pane draws their cards.
fn held_list(this: &mut Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let listed = this.tabs.held().listed();
    let items = listed.into_iter().enumerate().map(|(at, item)| {
        let id = if item.draft {
            CardId::Draft(item.id)
        } else {
            CardId::Finding(item.id)
        };
        let card = Card {
            id,
            send: item.send,
            detail: Vec::new(),
            selected: false,
        };
        let buttons = card.actions().map(|(act, label)| {
            let control = match act {
                CardAct::Toggle => DIFF_CARD_TOGGLE,
                CardAct::Comment => DIFF_CARD_COMMENT,
                CardAct::Edit => DIFF_CARD_EDIT,
                CardAct::Discard => DIFF_CARD_DISCARD,
            };
            Button::new((control.as_str(), at), label, &this.launched.theme)
                .in_bar()
                .variant(Variant::Ghost)
                .on_press(
                    control,
                    cx.listener(move |shell, _: &ClickEvent, _, cx| {
                        press_card(shell, id, act, cx);
                        cx.notify();
                    }),
                )
        });
        div()
            .flex_none()
            .flex()
            .flex_col()
            .child(lines_view::listed_wrapping(
                &item.lines,
                &this.launched.theme,
            ))
            .child(div().flex().flex_row().children(buttons))
    });

    div()
        .id("review-held-list")
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(&this.reviews.held_scroll)
        .children(items)
        .into_any_element()
}

fn review_diff_area(
    this: &mut Shell,
    window: &Window,
    hint: &'static str,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let picker = cx.weak_entity();
    let on_pick: OnPick = Rc::new(move |pick, window, cx| {
        picker
            .update(cx, |shell, cx| pick_in_review_diff(shell, pick, window, cx))
            .unwrap_or_default();
    });
    let shared = this.diff.header.prefs;
    let chosen = this
        .reviews
        .diff
        .pane()
        .and_then(|pane| pane.sync_prefs(shared));
    if let Some(chosen) = chosen {
        this.diff.header.prefs = chosen;
        this.save_layout(cx);
    }
    let status = this.reviews.diff.status();
    let scope = this.reviews.diff.scope();
    let beside = !this.reviews.diff.full();
    let asking = this.tabs.asking();
    let viewport = window.viewport_size();
    let width = f32::from(viewport.width) - this.reviews.agent.width;
    let chosen = this.picked_layout();
    // as last drawn: rows sized without them run below the window, and so does a line scrolled to
    let brief = if this
        .tabs
        .held()
        .brief(crate::providers::PROVIDERS.vocabulary())
        .is_some()
    {
        u32::from(this.reviews.brief_scroll.bounds().size.height)
    } else {
        0
    };
    let bar = if this.tabs.held().bar().is_some() {
        u32::from(this.reviews.bar_scroll.bounds().size.height)
    } else {
        0
    };
    if this.reviews.diff.pane().is_none() {
        return div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().p(px(f32::from(space::S8))).child(status))
            .child(held_list(this, cx))
            .into_any_element();
    }
    let Some(pane) = this.reviews.diff.pane() else {
        return div().into_any_element();
    };
    let height = u32::from(viewport.height)
        .saturating_sub(u32::from(size::TITLE_BAR))
        .saturating_sub(u32::from(size::PANE_HEADER));
    let ask = if !beside && asking {
        u32::from(ASK_BENEATH)
    } else {
        0
    };
    pane.resized(Size {
        width: u32::from(viewport.width).saturating_sub(u32::from(px(this.reviews.agent.width))),
        height: height.saturating_sub(brief.saturating_add(ask).saturating_add(bar)),
    });
    pane.fit_mode(beside, chosen);
    let count = read_label(
        pane.state().files().len(),
        pane.hidden().0,
        pane.state().everything(),
    );
    let files = pane.file_column(&on_pick);
    let menu = diff_open::row_menu("review-diff-menu", &this.launched.theme, &on_pick);
    let body = pane.view_opening(&on_pick, &menu);
    // beside the Claude panel the file column takes its share of the diff's own width, not of the window's
    let columns = match this.reviews.agent.width {
        panel if panel > 0.0 => {
            width
                - layout(
                    width + panel,
                    this.launched.section.list_width,
                    this.controller.column_shown(),
                )
                .sidebar
        }
        _ => width,
    };
    let header = review_header(this, window, (hint, scope), &on_pick, cx);
    full_diff::frame(
        &this.launched.theme,
        header,
        full_diff::Column {
            width: diff_files(columns),
            count,
            files,
        },
        body,
    )
}

/// The review diff's header: its pane is read only, and its scope button switches the review span.
fn review_header(
    this: &mut Shell,
    window: &Window,
    (hint, scope): (&'static str, Option<String>),
    on_pick: &OnPick,
    cx: &Context<'_, Shell>,
) -> Div {
    let viewport = window.viewport_size();
    let width = f32::from(viewport.width);
    let mut end = Vec::new();
    let full = Button::new("review-diff-full", hint, &this.launched.theme)
        .in_bar()
        .variant(Variant::Ghost)
        .on_press(
            REVIEW_FULL_DIFF,
            cx.listener(|shell, _, window, cx| {
                shell.reviews.diff.toggle_full();
                window.focus(&shell.window.focus, cx);
                cx.notify();
            }),
        );
    end.push((button_width(hint), full.into_any_element()));
    let span = scope.map(|scope| {
        let width = button_width(&scope);
        let button = Button::new("review-diff-scope", scope.clone(), &this.launched.theme)
            .in_bar()
            .variant(Variant::Ghost)
            .on_press(
                REVIEW_SPAN,
                cx.listener(|shell, _, _, cx| {
                    shell.reviews.diff.toggle_span();
                    cx.notify();
                }),
            );
        let shell = cx.weak_entity();
        let item = Item::new(scope).on_press(REVIEW_SPAN, move |_, cx| {
            shell
                .update(cx, |shell, cx| {
                    shell.reviews.diff.toggle_span();
                    cx.notify();
                })
                .unwrap_or_default();
        });
        Control {
            width,
            inline: button.into_any_element(),
            entries: vec![Entry::Item(item)],
        }
    });
    let sidebar = layout(
        width,
        this.launched.section.list_width,
        this.controller.column_shown(),
    )
    .sidebar;
    let header = this.reviews.diff.pane().map(|pane| {
        let mut controls =
            diff_header::view_controls("review-diff-layout", pane, &this.launched.theme, on_pick);
        controls.extend(span);
        ViewHeader {
            controls,
            menu: diff_header::menu_entries(pane, on_pick, Vec::new()),
            end,
            hint: None,
            keep_hint: false,
        }
    });
    let room = width - sidebar - this.reviews.agent.width;
    header.map_or_else(div, |header| {
        header.draw(&this.launched.theme, room, |entries| {
            header_row::more(this, REVIEW_HEADER, entries, cx)
        })
    })
}

pub(super) fn pick_in_review_diff(
    this: &mut Shell,
    pick: Pick,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    if let Pick::Open { file, line, target } = pick {
        let asked = diff_open::Asked { file, line, target };
        diff_open::from_review(this, asked, window, cx);
        return;
    }
    if let Pick::Card(id, act) = pick {
        press_card(this, id, act, cx);
    }
    if let Some(text) = this.reviews.diff.pick(pick) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
    ask_thread_write(this, window, cx);
    cx.notify();
}

/// A card's button does what the held pane does for it.
fn press_card(this: &mut Shell, id: CardId, act: CardAct, cx: &Context<'_, Shell>) {
    let held = this.tabs.held();
    match (id, act) {
        (CardId::Finding(id), CardAct::Toggle) => held.toggle_finding(id),
        (CardId::Finding(id), CardAct::Comment) => held.comment_finding(id),
        (CardId::Draft(id), CardAct::Edit) => held.edit_draft(id),
        (CardId::Draft(id), CardAct::Discard) => held.discard_draft(id),
        (CardId::Finding(_), CardAct::Edit | CardAct::Discard)
        | (CardId::Draft(_), CardAct::Toggle | CardAct::Comment) => {}
    }
    post_tab_calls(this, cx);
}

/// Carries out what a key on either PR list left for the shell.
pub(super) fn follow_list(this: &mut Shell, cx: &Context<'_, Shell>) {
    reveal_review(this);
    post_tab_calls(this, cx);
    if let Some(call) = this.tabs.prs_mut().take_merge() {
        header_host::merge_row(this, &call, cx);
    }
    if let Some(kind) = this.tabs.take_prs_refresh() {
        refresh_prs(this, kind, cx);
    }
}

fn refresh_prs(this: &Shell, kind: PrKind, cx: &Context<'_, Shell>) {
    let daemon = this.reach.daemon.clone().filter(|_| !this.link.down());
    cx.spawn(async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { post_refresh(daemon.as_ref(), kind) })
            .await;
        this.update(cx, |shell, cx| {
            shell.tabs.refreshed(result);
            shell.read_tab(Tab::Prs, cx);
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

fn post_refresh(daemon: Option<&Daemon>, kind: PrKind) -> Result<(), String> {
    let list = match kind {
        PrKind::Prs => "prs",
        PrKind::Reviews => "reviews",
    };
    daemon
        .ok_or_else(|| DOWN.to_owned())?
        .within(REFRESH_LIMIT)
        .post_reply(&format!("/refresh/prlist/{list}?force=1"))
        .map_err(|error| error.to_string())
        .and_then(|body| refresh_outcome(&body))
        .map_err(|why| format!("Refresh: {why}"))
}

fn load_review_diff(this: &Shell, job: DiffJob, cx: &Context<'_, Shell>) {
    let daemon = this.reach.daemon.clone();
    cx.spawn(async move |this, cx| {
        let loaded = cx
            .background_executor()
            .spawn(async move { job.load(daemon.as_ref()) })
            .await;
        this.update(cx, |shell, cx| show_review_diff(shell, loaded, cx))
            .unwrap_or_default();
    })
    .detach();
}

fn show_review_diff(this: &mut Shell, loaded: ReadDiffs, cx: &mut Context<'_, Shell>) {
    if this
        .reviews
        .diff
        .install(loaded, this.launched.theme.clone())
    {
        cx.notify();
    }
}

/// Carries out what a key or click in the review diff left for the shell.
pub(super) fn ask_thread_write(this: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if let Some(mode) = this.reviews.diff.take_layout() {
        this.keep_layout(mode, cx);
    }
    if let Some(post) = this.reviews.diff.take_post() {
        send_pending(this, post, cx);
    }
    let Some(ask) = this.reviews.diff.take_ask() else {
        return;
    };
    let shell = cx.entity().downgrade();
    let call = ask.call;
    let replying = ask.replying;
    let said = SharedString::from(ask.said);
    ConfirmDialog::new(ask.title, "Posted as you", ask.confirm)
        .body(move || div().child(said.clone()).into_any_element())
        .on_press(REVIEW_CONFIRM_WRITE, move |_, cx| {
            let replying = replying.clone();
            let _gone = shell.update(cx, |shell, cx| {
                send_thread_write(shell, &call, replying, cx);
            });
        })
        .open(&this.launched.theme, window, cx);
}

fn send_pending(this: &mut Shell, post: Post, cx: &mut Context<'_, Shell>) {
    let saving = post.saving;
    let pending = match post.call.and_then(|call| this.reach.actions.prepare(&call)) {
        Ok(pending) => pending.within(REMOVAL_LIMIT),
        Err(message) => {
            this.reviews.diff.posted(saving, Err(()));
            this.report(message);
            cx.notify();
            return;
        }
    };
    cx.spawn(async move |this, cx| {
        let sent = cx
            .background_executor()
            .spawn(async move { pending.send() })
            .await;
        this.update(cx, |shell, cx| {
            shell
                .reviews
                .diff
                .posted(saving, sent.as_ref().map(drop).map_err(drop));
            if let Err(message) = sent {
                shell.report(message);
            }
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

fn send_thread_write(
    this: &mut Shell,
    call: &ActionCall,
    replying: Option<String>,
    cx: &mut Context<'_, Shell>,
) {
    let pending = match this.reach.actions.prepare(call) {
        Ok(pending) => pending.within(REMOVAL_LIMIT),
        Err(message) => {
            this.report(message);
            cx.notify();
            return;
        }
    };
    cx.spawn(async move |this, cx| {
        let sent = cx
            .background_executor()
            .spawn(async move { pending.send() })
            .await;
        this.update(cx, |shell, cx| {
            match sent {
                Ok(()) => shell.reviews.diff.wrote(replying.as_deref()),
                Err(message) => shell.report(message),
            }
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}
