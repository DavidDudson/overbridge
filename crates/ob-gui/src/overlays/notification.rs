//! For something that happened elsewhere. It never takes the keyboard. Each leaves after a while unless the pointer is on it, one
//! that needs you soonest.

use std::time::Instant;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ClickEvent, Context, Div, EventEmitter, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Render, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};
use ob_gui_api::metrics::{radius, space, text};
use ob_gui_api::{Notice, NoticeKind, Notices, Posted, Theme, Token};

use super::surface;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::state_plate::{PlateState, StatePlate};

const WIDTH: f32 = 380.0;

/// What the pressed notice is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chosen(pub(crate) String);

const fn plate(kind: NoticeKind) -> PlateState {
    match kind {
        NoticeKind::NeedsYou => PlateState::Input,
        NoticeKind::Done => PlateState::Ready,
        NoticeKind::Failed => PlateState::CiFailing,
    }
}

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// `id` keeps its buttons apart from another card's.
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
        .py(px(f32::from(space::S16)))
        .pl(px(f32::from(space::S16)))
        .pr(px(f32::from(space::S8)))
        .child(StatePlate::new(theme, plate(notice.kind)))
        .child(words)
        .children(action)
        .child(dismiss)
}

/// Newest at the bottom. The caller places it.
pub(crate) struct NoticeStack {
    notices: Notices,
    theme: Theme,
    start: Instant,
    /// A one-shot; none while nothing is leaving.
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

    pub(crate) fn clear(&mut self, target: &str, cx: &mut Context<'_, Self>) {
        self.notices.clear(target);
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

    fn choose(&mut self, id: u64, target: Option<&str>, cx: &mut Context<'_, Self>) {
        if let Some(target) = target {
            cx.emit(Chosen(target.to_owned()));
        }
        self.notices.dismiss(id);
        self.changed(cx);
    }

    fn entry(&self, posted: &Posted, cx: &Context<'_, Self>) -> Stateful<Div> {
        let id = posted.id();
        let target = posted.notice().target.clone();
        let choose = |target: Option<String>| {
            cx.listener(move |stack, _: &ClickEvent, _, cx| {
                // The button must not reach the body under it.
                cx.stop_propagation();
                stack.choose(id, target.as_deref(), cx);
            })
        };
        let on_action = choose(target.clone());
        let on_body = target.map(|target| choose(Some(target)));
        let on_dismiss = cx.listener(move |stack, _: &ClickEvent, _, cx| {
            // The toast body opens its workspace.
            cx.stop_propagation();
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
        .when_some(on_body, |card, on_body| {
            card.clickable(&self.theme).on_click(on_body)
        })
        .debug_selector(|| "notice".to_owned())
        // A click on a notice reaches nothing under it, so the keyboard stays where it was.
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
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

#[cfg(test)]
mod tests {
    use gpui::{
        AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
        Modifiers, ParentElement as _, Render, Styled as _, TestAppContext, Window, div, point, px,
    };
    use ob_gui_api::{Notice, NoticeKind, Theme};
    use pretty_assertions::assert_eq;

    use super::NoticeStack;

    struct Host {
        root: FocusHandle,
        pane: FocusHandle,
        notices: Entity<NoticeStack>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            div()
                .size_full()
                .track_focus(&self.root)
                .child(div().w(px(10.0)).h(px(10.0)).track_focus(&self.pane))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .child(self.notices.clone()),
                )
        }
    }

    #[gpui::test]
    #[expect(clippy::arithmetic_side_effects, reason = "a point inside the card")]
    fn a_click_on_dismiss_drops_the_notice_and_leaves_the_keyboard_where_it_was(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_component::init);
        let (host, cx) = cx.add_window_view(|_, cx| Host {
            root: cx.focus_handle(),
            pane: cx.focus_handle(),
            notices: cx.new(|cx| NoticeStack::new(&Theme::darcula(), cx)),
        });
        let (pane, notices) =
            host.read_with(cx, |host, _| (host.pane.clone(), host.notices.clone()));
        cx.update(|window, cx| window.focus(&pane, cx));
        notices.update(cx, |stack, cx| {
            stack.post(
                Notice {
                    kind: NoticeKind::NeedsYou,
                    title: "#1 needs you".to_owned(),
                    detail: "a question".to_owned(),
                    action: None,
                    target: None,
                },
                cx,
            );
        });
        cx.run_until_parked();
        let card = cx.debug_bounds("notice").unwrap_or_default();

        cx.simulate_click(
            point(card.left() + px(20.0), card.center().y),
            Modifiers::none(),
        );
        assert!(cx.update(|window, _| pane.is_focused(window)));

        // Dismiss is the last thing in the card, inside its right padding.
        cx.simulate_click(
            point(card.right() - px(20.0), card.center().y),
            Modifiers::none(),
        );

        assert_eq!(
            notices.read_with(cx, |stack, _| stack.notices.shown().len()),
            0
        );
        assert!(cx.update(|window, _| pane.is_focused(window)));
    }
}
