use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement as _, IntoElement as _, ParentElement as _,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window, div, px, relative, rgb,
};
use ob_gui_api::control_ids::PERF_CARD_OPEN;
use ob_gui_api::{
    Theme, Token,
    metrics::{size, space, text},
};
use ob_gui_views::{DashItem, DashSection, Dashboard, Opens, Tile};

use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::fonts::{self, Typeset as _};
use crate::overlays::tooltip;
use crate::resource_icon::resource_label;

const CARD_MIN: f32 = 560.0;
const NAME: f32 = 180.0;
const TRACK: f32 = 80.0;
const VALUE: f32 = 80.0;
const BAR: f32 = 6.0;

type OnOpen = Rc<dyn Fn(Opens, &mut Window, &mut App)>;

fn tile(found: &Tile, theme: &Theme) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .p(px(f32::from(space::S12)))
        .border_1()
        .border_color(paint(Token::Line))
        .child(div().text_color(paint(Token::InkMuted)).child(found.label))
        .child(
            div()
                .typeset(text::HEADING)
                .text_color(paint(Token::InkBright))
                .child(found.value.clone()),
        )
        .child(
            div()
                .text_color(paint(Token::InkMuted))
                .child(found.note.clone()),
        )
}

fn row(id: (usize, usize), found: &DashItem, theme: &Theme) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let ink = if found.muted {
        Token::InkMuted
    } else {
        Token::Ink
    };

    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .min_h(px(f32::from(size::TOOL_ROW)))
        .child(tooltip::over(
            div()
                .w(px(NAME))
                .flex_none()
                .truncate()
                .text_color(paint(ink))
                .child(found.name.clone()),
            ElementId::Name(format!("perf-item-{}-{}", id.0, id.1).into()),
            found.hover.as_deref(),
            theme,
        ))
        .children(found.share.map(|share| {
            div()
                .w(px(TRACK))
                .h(px(BAR))
                .flex_none()
                .bg(paint(Token::Line))
                .child(
                    div()
                        .h_full()
                        .w(relative(f32::from(share) / 100.0))
                        .bg(paint(Token::InkMuted)),
                )
        }))
        .child(
            div()
                .w(px(VALUE))
                .flex_none()
                .text_color(paint(ink))
                .child(found.value.clone()),
        )
        .children(found.used.iter().map(|(resource, figure)| {
            resource_label(Some(*resource), figure.clone(), theme)
                .flex_none()
                .text_color(paint(Token::InkMuted))
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(paint(Token::InkMuted))
                .child(found.detail.clone()),
        )
        .children((!found.failed.is_empty()).then(|| {
            div()
                .flex_none()
                .text_color(paint(Token::StatusFailed))
                .child(found.failed.clone())
        }))
}

fn card(at: usize, found: &DashSection, picked: bool, theme: &Theme, open: &OnOpen) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let head = div()
        .id(("perf-section", at))
        .flex()
        .gap(px(f32::from(space::S8)))
        .pb(px(f32::from(space::S8)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(paint(Token::InkBright))
                .child(found.title.clone()),
        );
    let head = match found.opens {
        Some(opens) => {
            let open = Rc::clone(open);
            head.clickable(theme)
                .on_press(PERF_CARD_OPEN, move |_, window, cx| open(opens, window, cx))
                .child(
                    div()
                        .flex_none()
                        .text_color(paint(Token::InkMuted))
                        .child(format!("{} →", opens.view.label())),
                )
        }
        None => head,
    };
    let body = div()
        .flex()
        .flex_col()
        .p(px(f32::from(space::S12)))
        .border_1()
        .border_color(paint(if picked { Token::InkMuted } else { Token::Line }))
        .child(head)
        .children(
            (found.items.iter().enumerate()).map(|(index, item)| row((at, index), item, theme)),
        )
        .children(
            found
                .notes
                .iter()
                .map(|note| div().text_color(paint(Token::InkMuted)).child(note.clone())),
        );

    if found.wide {
        body.w_full().into_any_element()
    } else {
        body.flex_1().min_w(px(CARD_MIN)).into_any_element()
    }
}

pub(crate) fn dashboard(
    found: &Dashboard,
    picked: usize,
    theme: &Theme,
    scroll: &ScrollHandle,
    open: impl Fn(Opens, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let open: OnOpen = Rc::new(open);

    div()
        .id("perf-dashboard")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .flex()
        .flex_wrap()
        .content_start()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)))
        .font_family(fonts::MONO)
        .child(
            div()
                .w_full()
                .flex()
                .gap(px(f32::from(space::S8)))
                .children(found.tiles.iter().map(|found| tile(found, theme))),
        )
        .children(
            found
                .sections
                .iter()
                .enumerate()
                .map(|(at, section)| card(at, section, at == picked, theme, &open)),
        )
        .into_any_element()
}
