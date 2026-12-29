use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    Div, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use ob_gui_api::control_ids::{ControlId, RUNNING_OPEN, RUNNING_OPEN_LOG, RUNNING_RESTART};
use ob_gui_api::metrics::{running, space, text};
use ob_gui_api::{Theme, Token};

use crate::controls::button::Button;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::layout::PanelPlace;
use crate::lines_view;
use crate::pr_log::State;
use crate::running::{Entry, Intent};
use crate::running_view::OnIntent;

pub(crate) struct Panel<'a> {
    pub(crate) entry: &'a Entry,
    pub(crate) log: Option<&'a State>,
    pub(crate) scroll: &'a ScrollHandle,
    pub(crate) down: bool,
    pub(crate) place: PanelPlace,
    pub(crate) theme: &'a Theme,
    pub(crate) on_intent: &'a OnIntent,
}

fn button(
    panel: &Panel<'_>,
    control: ControlId,
    id: &'static str,
    label: &'static str,
    intent: Intent,
) -> Button {
    let on_intent = Rc::clone(panel.on_intent);

    Button::new(id, label, panel.theme).on_press(control, move |_, window, cx| {
        on_intent(intent.clone(), window, cx);
    })
}

fn ink(panel: &Panel<'_>, token: Token, value: impl Into<String>) -> Div {
    div()
        .text_color(paint(panel.theme, Some(token)))
        .child(value.into())
}

fn actions(panel: &Panel<'_>) -> Div {
    let app = &panel.entry.app;
    let row = || Box::new(app.clone());
    let open = app
        .url
        .clone()
        .map(|url| button(panel, RUNNING_OPEN, "panel-open", "Open", Intent::Open(url)));
    let restart = app.restartable.then(|| {
        button(
            panel,
            RUNNING_RESTART,
            "panel-restart",
            "Restart",
            Intent::Restart(row()),
        )
        .disabled(panel.down)
    });
    let toggle = button(
        panel,
        app.toggle.control(),
        "panel-toggle",
        app.toggle.label(),
        Intent::Toggle(row()),
    )
    .disabled(panel.down || app.blocked);

    div()
        .flex()
        .gap(px(f32::from(space::S6)))
        .children(open)
        .children(restart)
        .child(toggle)
}

fn log_body(panel: &Panel<'_>) -> impl IntoElement + use<> {
    let (body, token) = match panel.log {
        None | Some(State::Loading) => ("Reading the log…", Token::InkMuted),
        Some(State::Read(text)) => (text.as_str(), Token::Ink),
        Some(State::Failed(why)) => {
            lines_view::fault(why);
            ("Log unavailable", Token::InkMuted)
        }
    };

    div()
        .id("running-log")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(panel.scroll)
        .typeset(text::CODE)
        .text_color(paint(panel.theme, Some(token)))
        .children(body.lines().map(|line| div().child(line.to_owned())))
}

pub(crate) fn panel(panel: &Panel<'_>) -> Div {
    let entry = panel.entry;
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        });
    let facts = entry.facts(now_ms).into_iter().map(|(name, value)| {
        div()
            .flex()
            .gap(px(f32::from(space::S8)))
            .child(
                ink(panel, Token::InkMuted, name)
                    .flex_none()
                    .w(px(running::FACT)),
            )
            .child(ink(panel, Token::Ink, value).flex_1().min_w_0())
    });
    let log_head = div()
        .flex()
        .items_center()
        .justify_between()
        .child(ink(panel, Token::InkBright, "Log").typeset(text::LABEL_STRONG))
        .child(button(
            panel,
            RUNNING_OPEN_LOG,
            "panel-log",
            "Open the whole log",
            Intent::Log(entry.app.log.clone()),
        ));
    let frame = div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)))
        .border_color(paint(panel.theme, Some(Token::Line)));
    let frame = match panel.place {
        PanelPlace::Beside => frame.w(px(running::PANEL)).h_full().border_l_1(),
        PanelPlace::Below => frame.w_full().h(px(running::PANEL_BELOW)).border_t_1(),
    };

    frame
        .child(ink(panel, Token::InkBright, entry.title()).typeset(text::HEADING))
        .child(ink(panel, Token::Ink, entry.owner.clone()))
        .child(actions(panel))
        .children(facts)
        .child(log_head)
        .child(log_body(panel))
}
