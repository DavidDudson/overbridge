//! The title bar's milestones control: a borderless icon that widens to announce each new milestone.

use std::time::{Duration, SystemTime};

use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, ElementId, InteractiveElement as _,
    IntoElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled, Window, div, px,
};
use ob_gui_api::control_ids::TITLE_MILESTONES;
use ob_gui_api::metrics::{motion, size};

use super::Shell;
use crate::controls::button::{Button, Variant};
use crate::lucide::Lucide;
use crate::milestones::{self, Step};

/// Takes a read of the log. Returns whether to redraw.
pub(super) fn read(shell: &mut Shell, body: Option<String>, cx: &Context<'_, Shell>) -> bool {
    shell
        .menus
        .milestones
        .focus
        .get_or_insert_with(|| cx.focus_handle());
    let before = shell.menus.milestones.news.shown();
    let open = shell.menus.milestones.apply(body);
    let announced = shell.menus.milestones.news.shown() != before;
    if announced {
        arm(shell, cx);
    }

    open || announced
}

/// Waits out the step on show, then moves to the next.
fn arm(shell: &mut Shell, cx: &Context<'_, Shell>) {
    shell.menus.milestones.wait = shell.menus.milestones.news.shown().map(|(step, _)| {
        let wait = Duration::from_millis(u64::from(match step {
            Step::What => motion::NEWS_WHAT_MS,
            Step::Which => motion::NEWS_WHICH_MS,
            Step::Closing => motion::NEWS_SLIDE_MS,
        }));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |shell, cx| {
                shell.menus.milestones.news.advance(cx.reduce_motion());
                arm(shell, cx);
                cx.notify();
            })
            .unwrap_or_default();
        })
    });
}

/// A press closes an open log. Else, while it announces, it opens that item; at rest it opens the log.
fn press(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let news = &mut shell.menus.milestones.news;
    match (!shell.menus.milestones.open)
        .then(|| news.take())
        .flatten()
    {
        Some(entry) => {
            let listed: Vec<&str> = shell
                .controller
                .workspaces()
                .cards()
                .iter()
                .map(|card| card.ws.as_str())
                .collect();
            let spot = milestones::line(&entry, now_ms(), &listed).target;
            shell.menus.milestones.open = false;
            arm(shell, cx);
            shell.open_spot(&spot, window, cx);
        }
        None => shell.menus.milestones.open = !shell.menus.milestones.open,
    }
    cx.notify();
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// The share of the free width the control takes, over the width of what it says.
fn widened<E: Styled>(mut element: E, share: f32) -> E {
    element.style().flex_grow = Some(share);
    element
}

pub(super) fn control(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let entity = cx.entity().downgrade();
    let hover = entity.clone();
    let shown = shell.menus.milestones.news.shown();
    let mut button = Button::new(
        "title-milestones",
        shell.menus.milestones.news.text().unwrap_or_default(),
        &shell.launched.theme,
    )
    .icon(Lucide::Milestone)
    .variant(Variant::Bare {
        lit: shown.is_some(),
    })
    .on_press(TITLE_MILESTONES, move |_, window, cx| {
        let _gone = entity.update(cx, |shell, cx| press(shell, window, cx));
    });
    if let Some(focus) = &shell.menus.milestones.focus {
        button = button.focus_handle(focus);
    }
    let slot = div()
        .id("milestones-hover")
        .debug_selector(|| "title-milestones".to_owned())
        .flex_basis(px(f32::from(size::CONTROL_BAR)))
        .min_w(px(f32::from(size::CONTROL_BAR)))
        .overflow_hidden()
        .on_hover(move |&over, _, cx| {
            let _gone = hover.update(cx, |shell, _| shell.menus.milestones.over_button = over);
        })
        .child(button);

    let Some((step, episode)) = shown else {
        return slot.flex_none().into_any_element();
    };
    if cx.reduce_motion() {
        return widened(slot, 1.0).into_any_element();
    }
    let closing = step == Step::Closing;
    let id = if closing {
        "milestones-closing"
    } else {
        "milestones-opening"
    };
    let slide = Duration::from_millis(u64::from(motion::NEWS_SLIDE_MS));

    slot.with_animation(
        ElementId::from((id, episode)),
        Animation::new(slide),
        move |slot, done| widened(slot, if closing { 1.0 - done } else { done }),
    )
    .into_any_element()
}
