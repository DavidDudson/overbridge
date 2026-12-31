//! The bar pinned under the review diff that finishes the review.

use crate::click_log::Press as _;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::lines_view;
use crate::overlays::dialog::Dialog as ConfirmDialog;
use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, relative,
};
use ob_gui_api::Token;
use ob_gui_api::control_ids::{
    ControlId, REVIEW_APPROVE, REVIEW_COMMENT, REVIEW_CONFIRM_SUBMIT, REVIEW_DISMISS,
    REVIEW_OVERALL, REVIEW_REQUEST_CHANGES, REVIEW_SEND_ANYWAY, REVIEW_WRITE_FOR_ME,
};
use ob_gui_api::metrics::space;
use ob_gui_views::{FinishAs, HeldPane, ViewLine};

use super::{BENEATH, Shell};

const fn control(verdict: FinishAs) -> ControlId {
    match verdict {
        FinishAs::Comment => REVIEW_COMMENT,
        FinishAs::Approve => REVIEW_APPROVE,
        FinishAs::RequestChanges => REVIEW_REQUEST_CHANGES,
        FinishAs::Dismiss => REVIEW_DISMISS,
    }
}

/// A press on the bar acts on the held pane, then sends what it left.
fn button(
    this: &Shell,
    label: &'static str,
    id: ControlId,
    press: fn(&mut HeldPane),
    cx: &Context<'_, Shell>,
) -> Button {
    Button::new(id.as_str(), label, &this.theme)
        .in_bar()
        .on_single_press(
            id,
            cx.listener(move |shell, _: &ClickEvent, _, cx| {
                press(shell.tabs.held());
                send(shell, cx);
            }),
        )
}

fn send(shell: &mut Shell, cx: &mut Context<'_, Shell>) {
    while let Some((from, call)) = shell.tabs.take_call() {
        shell.post_tab_call(from, call, cx);
    }
    cx.notify();
}

fn finish_button(
    this: &Shell,
    (verdict, open, picked): (FinishAs, bool, bool),
    cx: &Context<'_, Shell>,
) -> Button {
    // the one picked by key is what Enter performs
    let variant = match (picked, verdict) {
        (true, _) => Variant::Primary,
        (false, FinishAs::Dismiss) => Variant::Ghost,
        (false, _) => Variant::Secondary,
    };
    Button::new(control(verdict).as_str(), verdict.label(), &this.theme)
        .in_bar()
        .variant(variant)
        .disabled(!open)
        .on_single_press(
            control(verdict),
            cx.listener(move |shell, _: &ClickEvent, window, cx| {
                let Some(asked) = shell.tabs.held().submission(verdict) else {
                    return;
                };
                let entity = cx.entity().downgrade();
                let message = asked.message().to_owned();
                let dialog = ConfirmDialog::new(asked.title().to_owned(), message, verdict.label());
                let dialog = if verdict == FinishAs::Dismiss {
                    dialog.destructive()
                } else {
                    dialog
                };
                dialog
                    .on_press(REVIEW_CONFIRM_SUBMIT, move |_, cx| {
                        let asked = asked.clone();
                        let _gone = entity.update(cx, |shell, cx| {
                            shell.tabs.held().send_submission(asked);
                            send(shell, cx);
                        });
                    })
                    .open(&shell.theme, window, cx);
            }),
        )
}

/// None until the review is read.
pub(super) fn finish_bar(this: &mut Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let bar = this.tabs.held().bar()?;
    let gap = px(f32::from(space::S8));
    let row = || div().flex().flex_row().flex_wrap().items_center().gap(gap);
    let overall = bar.overall.map_or_else(
        || ViewLine::plain("Write an overall comment", Token::InkMuted),
        |text| ViewLine::plain(text, Token::Ink),
    );
    let force = bar.force.map(|forced| {
        let label = if forced {
            "Sending anyway"
        } else {
            "Send anyway"
        };
        button(this, label, REVIEW_SEND_ANYWAY, HeldPane::toggle_force, cx)
    });
    let verdicts = bar.choices.map(|(verdict, open)| {
        finish_button(this, (verdict, open, bar.chosen == Some(verdict)), cx)
    });

    Some(
        div()
            .id("review-finish")
            .flex_none()
            .max_h(relative(BENEATH))
            .overflow_y_scroll()
            .track_scroll(&this.reviews.bar_scroll)
            .flex()
            .flex_col()
            .gap(gap)
            .p(gap)
            .border_t_1()
            .border_color(paint(&this.theme, Some(Token::Line)))
            .child(
                row()
                    .child(div().flex_1().min_w_0().child(bar.counts))
                    .child(button(
                        this,
                        "Write it for me",
                        REVIEW_WRITE_FOR_ME,
                        HeldPane::write_it_for_me,
                        cx,
                    )),
            )
            .child(
                lines_view::listed_wrapping(&[overall], &this.theme)
                    .id("review-overall")
                    .flex_none()
                    .border_1()
                    .border_color(paint(&this.theme, Some(Token::Line)))
                    .clickable(&this.theme)
                    .on_press(
                        REVIEW_OVERALL,
                        cx.listener(|shell, _: &ClickEvent, _, cx| {
                            shell.tabs.held().write_overall();
                            cx.notify();
                        }),
                    ),
            )
            .children(
                (!bar.status.is_empty())
                    .then(|| lines_view::listed_wrapping(&bar.status, &this.theme)),
            )
            .child(row().children(force).children(verdicts))
            .into_any_element(),
    )
}
