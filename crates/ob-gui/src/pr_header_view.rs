use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, deferred, div, px,
};
use ob_gui_api::metrics::{radius, space, text};
use ob_gui_api::{Header, HeaderPr, Theme, Token};

use crate::controls::button::Button;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::overlays::surface;
use crate::pr_header::{self, CARD_ROW, ROW};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Press {
    Toggle,
    Close,
    OverDetails(bool),
    Merge,
    Open(String),
    Copy(String),
}

pub(crate) type OnPress = Rc<dyn Fn(Press, &mut Window, &mut App)>;

fn words(text: impl Into<String>, token: Token, theme: &Theme) -> impl IntoElement {
    div()
        .flex_none()
        .text_color(paint(theme, Some(token)))
        .child(text.into())
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct MergeButton<'a> {
    pub(crate) label: &'static str,
    pub(crate) hint: &'a str,
    pub(crate) disabled: bool,
}

fn title_row(
    header: &Header,
    open: bool,
    merge: Option<MergeButton<'_>>,
    theme: &Theme,
    on_press: &OnPress,
) -> impl IntoElement {
    let merge = merge.map(|merge| {
        let on_press = Rc::clone(on_press);
        Button::new("pr-merge", merge.label, theme)
            .hint(merge.hint.to_owned())
            .disabled(merge.disabled)
            .on_click(move |_, window, cx| on_press(Press::Merge, window, cx))
    });
    let lead = pr_header::lead(header);
    let details = lead.map(|_| {
        let on_press = Rc::clone(on_press);
        IconButton::new(
            "pr-details",
            Lucide::GitPullRequest,
            "Pull request details",
            theme,
        )
        .on(open)
        .on_click(move |_, window, cx| on_press(Press::Toggle, window, cx))
    });
    let details = details.map(|button| {
        let on_press = Rc::clone(on_press);
        div()
            .id("pr-details-hover")
            .flex_none()
            .on_hover(move |over, window, cx| on_press(Press::OverDetails(*over), window, cx))
            .child(button)
    });

    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .h(px(f32::from(ROW)))
        .px(px(f32::from(space::S8)))
        .children(
            header
                .item
                .clone()
                .map(|item| words(item, Token::InkMuted, theme)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .typeset(text::LABEL_STRONG)
                .child(pr_header::title(header).unwrap_or_default().to_owned()),
        )
        .children(
            header
                .priority
                .as_ref()
                .map(|priority| words(priority.name.clone(), Token::InkMuted, theme)),
        )
        .children(lead.map(|pr| {
            let (word, token) = pr_header::state_word(pr);
            words(word, token, theme)
        }))
        .children(
            lead.and_then(pr_header::checks_text)
                .map(|(checks, token)| {
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(paint(theme, Some(token)))
                        .child(checks)
                }),
        )
        .children(merge)
        .children(details)
}

fn pr_row(
    index: usize,
    repo: &str,
    pr: &HeaderPr,
    theme: &Theme,
    on_press: &OnPress,
) -> impl IntoElement {
    let (word, token) = pr_header::state_word(pr);
    let layer = pr
        .layer
        .map_or_default(|layer| format!(" {}/{}", layer.number, layer.of));
    let links = (!pr.url.is_empty()).then(|| {
        let open = Rc::clone(on_press);
        let copy = Rc::clone(on_press);
        let (opened, copied) = (pr.url.clone(), pr.url.clone());
        div()
            .flex()
            .gap(px(f32::from(space::S8)))
            .child(
                Button::new(("pr-open", index), "Open in browser", theme)
                    .on_click(move |_, window, cx| open(Press::Open(opened.clone()), window, cx)),
            )
            .child(
                Button::new(("pr-copy", index), "Copy link", theme)
                    .icon(Lucide::Copy)
                    .on_click(move |_, window, cx| {
                        copy(Press::Copy(copied.clone()), window, cx);
                    }),
            )
    });

    div()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)))
        .child(
            div()
                .flex()
                .gap(px(f32::from(space::S8)))
                .child(words(
                    format!("{repo} #{}{layer}", pr.number),
                    Token::InkMuted,
                    theme,
                ))
                .child(div().flex_1().min_w_0().truncate().child(pr.title.clone()))
                .child(words(word, token, theme)),
        )
        .children(pr_header::reviewers_text(pr).map(|listed| words(listed, Token::InkMuted, theme)))
        .children(pr_header::checks_text(pr).map(|(checks, token)| words(checks, token, theme)))
        .children(links)
}

fn details(header: &Header, theme: &Theme, on_press: &OnPress) -> impl IntoElement {
    let close = Rc::clone(on_press);
    let rows: Vec<_> = header
        .repos
        .iter()
        .flat_map(|repo| repo.prs.iter().map(|pr| (repo.repo.as_str(), pr)))
        .enumerate()
        .map(|(index, (repo, pr))| pr_row(index, repo, pr, theme, on_press))
        .collect();

    surface(div(), theme, radius::POPUP)
        .occlude()
        .w(px(440.0))
        .flex()
        .flex_col()
        .on_mouse_down_out(move |_, window, cx| close(Press::Close, window, cx))
        .children(rows)
}

pub(crate) fn header(
    header: &Header,
    open: bool,
    merge: Option<MergeButton<'_>>,
    theme: &Theme,
    on_press: &OnPress,
) -> Option<AnyElement> {
    if !pr_header::shown(header) {
        return None;
    }
    let card = pr_header::card_line(header).map(|line| {
        div()
            .h(px(f32::from(CARD_ROW)))
            .px(px(f32::from(space::S8)))
            .truncate()
            .text_color(paint(theme, Some(Token::InkMuted)))
            .child(line)
    });
    let popover = (open && pr_header::lead(header).is_some()).then(|| {
        deferred(
            div()
                .absolute()
                .top(px(f32::from(ROW)))
                .right(px(f32::from(space::S8)))
                .child(details(header, theme, on_press)),
        )
    });

    Some(
        div()
            .relative()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(paint(theme, Some(Token::Line)))
            .child(title_row(header, open, merge, theme, on_press))
            .children(card)
            .children(popover)
            .into_any_element(),
    )
}
