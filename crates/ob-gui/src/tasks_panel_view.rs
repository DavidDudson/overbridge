//! Draws the Tasks panel; what it says is decided in `tasks_panel`.

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::TASKS_PANEL_HIDE;
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};

use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::indicators::Kind;
use crate::lucide::Lucide;
use crate::state_glyph::StateGlyph;
use crate::tasks_panel::{Body, Panel, Row};

fn row(one: &Row, theme: &Theme) -> Div {
    let title_ink = if one.current {
        Token::InkBright
    } else {
        one.state.ink()
    };
    let line = div()
        .flex()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S4)))
        .child(
            StateGlyph::new(one.glyph, paint(theme, Some(one.state.ink())))
                .sized(size::PRIORITY_ICON),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(paint(theme, Some(title_ink)))
                .child(title(one, theme))
                .children(one.from.clone().map(|from| {
                    div()
                        .text_color(paint(theme, Some(Token::InkMuted)))
                        .child(from)
                })),
        )
        .children(one.note.clone().map(|note| {
            div()
                .max_w_1_2()
                .text_color(paint(theme, Some(Token::InkMuted)))
                .child(note)
        }));

    if one.current {
        line.bg(paint(theme, Some(Token::Selected)))
    } else {
        line
    }
}

/// The inbox icon leads the title of a task an automated message opened.
fn title(one: &Row, theme: &Theme) -> Div {
    let icon = one.automated.then(|| {
        div()
            .debug_selector(|| "tasks-panel-automated".to_owned())
            .flex_none()
            .child(
                Icon::new(Lucide::Inbox)
                    .with_size(px(f32::from(size::PRIORITY_ICON)))
                    .text_color(paint(theme, Some(Token::InkMuted))),
            )
    });

    div()
        .flex()
        .items_start()
        .gap(px(f32::from(space::S4)))
        .children(icon)
        .child(div().flex_1().min_w_0().child(one.title.clone()))
}

pub(crate) fn view(
    panel: &Panel,
    theme: &Theme,
    on_hide: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let muted = paint(theme, Some(Token::InkMuted));
    let header = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S4)))
        .border_b_1()
        .border_color(paint(theme, Some(Token::Line)))
        .child(StateGlyph::new(
            Kind::Tasks.glyph(),
            paint(theme, Some(Token::InkBright)),
        ))
        .child(
            div()
                .text_color(paint(theme, Some(Token::InkBright)))
                .child("Tasks"),
        )
        .child(div().flex_1().text_color(muted).child(panel.head.clone()))
        .child(
            div()
                .debug_selector(|| "tasks-panel-hide".to_owned())
                .child(
                    IconButton::new("tasks-panel-hide", Lucide::Close, "Hide", theme)
                        .on_press(TASKS_PANEL_HIDE, move |_, window, cx| on_hide(window, cx)),
                ),
        );
    let content: Vec<Div> = match &panel.body {
        Body::Said(words) => vec![
            div()
                .px(px(f32::from(space::S12)))
                .py(px(f32::from(space::S8)))
                .text_color(muted)
                .child(*words),
        ],
        Body::Listed { tasks, criteria } => {
            let head = (!criteria.is_empty()).then(|| {
                div()
                    .px(px(f32::from(space::S12)))
                    .pt(px(f32::from(space::S12)))
                    .pb(px(f32::from(space::S4)))
                    .text_color(muted)
                    .child("Acceptance criteria")
            });

            tasks
                .iter()
                .map(|one| row(one, theme))
                .chain(head)
                .chain(criteria.iter().map(|one| row(one, theme)))
                .collect()
        }
    };

    div()
        .debug_selector(|| "tasks-panel".to_owned())
        .size_full()
        .flex()
        .flex_col()
        .typeset(text::CAPTION)
        .child(header)
        .child(
            div()
                .id("tasks-panel-rows")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .py(px(f32::from(space::S4)))
                .children(content),
        )
        .into_any_element()
}
