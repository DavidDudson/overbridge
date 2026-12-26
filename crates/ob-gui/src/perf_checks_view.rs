use std::rc::Rc;

use gpui::{AnyElement, IntoElement as _, ParentElement as _, Styled as _, div, px, rgb};
use ob_gui_api::{Theme, Token, metrics::space};
use ob_gui_views::PerfChecks;

use crate::controls::button::{Button, Variant};
use crate::perf_view::{OnPick, Pick};

pub(crate) fn bar(checks: &PerfChecks, theme: &Theme, pick: &OnPick) -> Option<AnyElement> {
    let picked = checks.picked()?;
    let paint = |token: Token| rgb(theme.color(token).hex());
    let press = |id: &'static str,
                 label: &'static str,
                 key: (&'static str, bool),
                 hint: &'static str,
                 variant: Variant|
     -> AnyElement {
        let pick = Rc::clone(pick);
        Button::new(id, label, theme)
            .variant(variant)
            .hint(hint)
            .on_click(move |_, window, cx| pick(Pick::Key(key.0, key.1), window, cx))
            .into_any_element()
    };
    let buttons = if picked.asking {
        vec![
            div()
                .text_color(paint(Token::InkBright))
                .child("Kill this check?")
                .into_any_element(),
            press(
                "check-kill-yes",
                "Kill check",
                ("y", false),
                "y",
                Variant::Danger,
            ),
            press(
                "check-kill-no",
                "Keep check",
                ("n", false),
                "n",
                Variant::Ghost,
            ),
        ]
    } else {
        let mut out = Vec::new();
        if picked.movable {
            out.push(press(
                "check-up",
                "Move up",
                ("k", true),
                "shift-k",
                Variant::Ghost,
            ));
            out.push(press(
                "check-down",
                "Move down",
                ("j", true),
                "shift-j",
                Variant::Ghost,
            ));
        }
        out.push(press(
            "check-kill",
            "Kill",
            ("d", false),
            "d",
            Variant::Ghost,
        ));
        out
    };

    Some(
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .p(px(f32::from(space::S8)))
            .border_t_1()
            .border_color(paint(Token::Line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_color(paint(Token::InkBright))
                            .child(picked.title),
                    )
                    .child(div().text_color(paint(Token::InkMuted)).child(picked.state)),
            )
            .children(buttons)
            .into_any_element(),
    )
}
