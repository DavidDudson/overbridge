use gpui::{AnyElement, Div, IntoElement as _, ParentElement as _, Styled as _, div, px};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};

use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::overlays::dialog::Dialog;
use crate::removal::Removal;

pub(crate) const WIDTH: u16 = 580;

pub(crate) fn dialog(removal: &Removal, theme: &Theme) -> Dialog {
    let (shown, colours) = (removal.clone(), theme.clone());
    let dialog = Dialog::new(
        removal.title.clone(),
        removal.message.clone(),
        removal.confirm.label,
    )
    .width(WIDTH)
    .body(move || body(&shown, &colours));

    if removal.destructive {
        dialog.destructive()
    } else {
        dialog
    }
}

fn row(theme: &Theme, ink: Token) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .typeset(text::LABEL)
        .text_color(paint(theme, Some(ink)))
}

fn icon(shape: Lucide, ink: Token, theme: &Theme) -> Icon {
    Icon::new(shape)
        .with_size(px(f32::from(size::ICON)))
        .text_color(paint(theme, Some(ink)))
}

fn body(removal: &Removal, theme: &Theme) -> AnyElement {
    let lost = !(removal.losses.is_empty() && removal.blocked.is_empty());
    let block = lost.then(|| {
        div()
            .flex()
            .flex_col()
            .gap(px(f32::from(space::S8)))
            .p(px(f32::from(space::S12)))
            .border_1()
            .border_color(paint(theme, Some(Token::StatusFailed)))
            .child(
                row(theme, Token::StatusFailed)
                    .child(icon(Lucide::TriangleAlert, Token::StatusFailed, theme))
                    .child("These exist only on this machine"),
            )
            .children(removal.losses.iter().map(|loss| {
                row(theme, Token::InkBright)
                    .child(loss.count.to_string())
                    .child(loss.label)
                    .child(div().flex_1())
                    .child(
                        div()
                            .truncate()
                            .text_color(paint(theme, Some(Token::InkMuted)))
                            .child(loss.detail.clone()),
                    )
            }))
            .children(
                removal
                    .blocked
                    .iter()
                    .map(|why| row(theme, Token::InkBright).child(why.clone())),
            )
    });
    let safe = removal
        .safe
        .as_ref()
        .map(|line| row(theme, Token::InkMuted).child(line.clone()));

    div()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S12)))
        .children(block)
        .children(safe)
        .into_any_element()
}
