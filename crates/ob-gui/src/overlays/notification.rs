//! `Notification`: says something happened elsewhere. It never takes the keyboard. One that needs you stays; the rest
//! leave after a while unless the pointer is on them.

use std::time::Instant;

use gpui::{
    App, ClickEvent, Context, Div, EventEmitter, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Task, Window, div, px,
};
use ob_gui_api::metrics::{radius, space, text};
use ob_gui_api::{Notice, NoticeKind, Notices, Posted, Theme, Token};

use super::surface;
use crate::controls::button::Button;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::state_plate::{PlateState, StatePlate};

const WIDTH: f32 = 380.0;

/// The button of the notice with this id was pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Chosen(pub(crate) u64);

const fn plate(kind: NoticeKind) -> PlateState {
    match kind {
        NoticeKind::NeedsYou => PlateState::Input,
        NoticeKind::Done => PlateState::Ready,
        NoticeKind::Failed => PlateState::CiFailing,
    }
}

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One notice. `id` keeps its buttons apart from another card's.
pub(crate) fn card(
    id: u64,
    notice: &Notice,
    theme: &Theme,
    on_action: OnClick,
    on_dismiss: OnClick,
) -> Stateful<Div> {
    let colour = |token| paint(theme, Some(token));
    let words = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .typeset(text::LABEL)
                .font_weight(FontWeight::BOLD)
                .text_color(colour(Token::InkBright))
                .child(SharedString::from(notice.title.clone())),
        )
        .child(
            div()
                .typeset(text::CAPTION)
                .text_color(colour(Token::InkMuted))
                .child(SharedString::from(notice.detail.clone())),
        );
    let action = notice
        .action
        .clone()
        .map(|label| Button::new(("notice-action", id), label, theme).on_click(on_action));
    let dismiss = IconButton::new(("notice-dismiss", id), Lucide::Close, "Dismiss", theme)
        .on_click(on_dismiss);
    surface(div(), theme, radius::POPUP)
        .id(("notice", id))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.0))
        .w(px(WIDTH))
        .py(px(10.0))
        .pl(px(f32::from(space::S12)))
        .pr(px(f32::from(space::S8)))
        .child(StatePlate::new(theme, plate(notice.kind)))
        .child(words)
        .children(action)
        .child(dismiss)
}

/// The notices of a window, newest at the bottom. The caller places it.
pub(crate) struct NoticeStack {
    notices: Notices,
    theme: Theme,
    start: Instant,
    /// The one shot that drops the next notice to leave. None while nothing is leaving.
    timer: Option<Task<()>>,
}

impl EventEmitter<Chosen> for NoticeStack {}

impl NoticeStack {
    pub(crate) fn new(theme: &Theme, cx: &Context<'_, Self>) -> Self {
        Self {
            notices: Notices::default(),
            theme: theme.clone(),
            start: cx.background_executor().now(),
            timer: None,
        }
    }

    pub(crate) fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    pub(crate) fn post(&mut self, notice: Notice, cx: &mut Context<'_, Self>) {
        let now = self.now(cx);
        self.notices.post(now, notice);
        self.changed(cx);
    }

    fn now(&self, cx: &App) -> std::time::Duration {
        cx.background_executor()
            .now()
            .saturating_duration_since(self.start)
    }

    fn changed(&mut self, cx: &mut Context<'_, Self>) {
        let wait = self
            .notices
            .next_expiry()
            .map(|at| at.saturating_sub(self.now(cx)));
        self.timer = wait.map(|wait| {
            let timer = cx.background_executor().timer(wait);
            cx.spawn(async move |stack, cx| {
                timer.await;
                // The stack may have closed with its window.
                drop(stack.update(cx, Self::expire));
            })
        });
        cx.notify();
    }

    fn expire(&mut self, cx: &mut Context<'_, Self>) {
        self.notices.expire(self.now(cx));
        self.changed(cx);
    }

    fn entry(&self, posted: &Posted, cx: &Context<'_, Self>) -> Stateful<Div> {
        let id = posted.id();
        let on_action = cx.listener(move |stack, _: &ClickEvent, _, cx| {
            cx.emit(Chosen(id));
            stack.notices.dismiss(id);
            stack.changed(cx);
        });
        let on_dismiss = cx.listener(move |stack, _: &ClickEvent, _, cx| {
            stack.notices.dismiss(id);
            stack.changed(cx);
        });
        card(
            id,
            posted.notice(),
            &self.theme,
            Box::new(on_action),
            Box::new(on_dismiss),
        )
        .on_hover(cx.listener(move |stack, over: &bool, _, cx| {
            let now = stack.now(cx);
            stack.notices.hover(now, id, *over);
            stack.changed(cx);
        }))
    }
}

impl Render for NoticeStack {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let older = self.notices.hidden();
        let count = (older > 0).then(|| {
            div()
                .typeset(text::CAPTION)
                .text_color(paint(&self.theme, Some(Token::InkMuted)))
                .child(SharedString::from(format!("{older} more")))
        });
        let cards: Vec<_> = self
            .notices
            .shown()
            .iter()
            .map(|posted| self.entry(posted, cx))
            .collect();
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(f32::from(space::S8)))
            .children(count)
            .children(cards)
    }
}
