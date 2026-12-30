//! The Repos page's body: a row per registered repo, the duplicate hint and the add form.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Div, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div,
    px,
};
use ob_gui_api::control_ids::{SETTINGS_REPO, SETTINGS_REPO_ADD, SETTINGS_REPO_FORM};
use ob_gui_api::metrics::{settings as sizes, space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{AddRepo, Duplicate, RepoAct, RepoRow, SettingsPane};

use super::{Act, OnAct, button, ink, space_px};
use crate::controls::bound_input::bound_input;
use crate::controls::button::Variant;
use crate::controls::paint;
use crate::controls::text_field::TextField;

fn cell(theme: &Theme, top: String, token: Token, under: String) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(ink(theme, text::LABEL, token).child(top))
        .child(ink(theme, text::CAPTION, Token::InkMuted).child(under))
}

fn row(repo: RepoRow, theme: &Theme, on_act: &OnAct) -> Div {
    let label = match repo.act {
        RepoAct::Drop => "Drop",
        RepoAct::Confirm => "Drop anyway",
        RepoAct::Keep => "Keep",
    };
    let held = match (repo.workspaces.is_empty(), repo.act) {
        (true, _) => String::new(),
        (false, RepoAct::Confirm) => format!("Still used by {}", repo.workspaces),
        (false, _) => format!("Used by {}", repo.workspaces),
    };
    let token = if repo.moved || repo.dropping {
        Token::StatusAttention
    } else {
        Token::Ink
    };
    let id = SharedString::from(format!("settings-repo-{}", repo.name));
    let press = button(
        id,
        label,
        theme,
        (SETTINGS_REPO, Act::Repo(repo.name.clone())),
        on_act,
    );

    div()
        .flex()
        .items_center()
        .gap(space_px(space::S12))
        .py(space_px(space::S12))
        .border_b_1()
        .border_color(paint(theme, Some(Token::Line)))
        .child(cell(theme, repo.name, Token::InkBright, held))
        .child(cell(theme, repo.on_github, token, String::new()))
        .child(cell(theme, repo.shell, Token::Ink, repo.shell_from))
        .child(
            div()
                .w(px(sizes::REPO_ACTION))
                .flex()
                .flex_none()
                .justify_end()
                .child(press.variant(if repo.act == RepoAct::Confirm {
                    Variant::Danger
                } else {
                    Variant::Secondary
                })),
        )
}

fn duplicate(found: Duplicate, theme: &Theme, on_act: &OnAct) -> Div {
    div()
        .flex()
        .items_center()
        .gap(space_px(space::S12))
        .py(space_px(space::S12))
        .child(cell(theme, found.title, Token::StatusAttention, found.detail).flex_1())
        .child(button(
            "settings-repo-duplicate",
            "Drop",
            theme,
            (SETTINGS_REPO, Act::Repo(found.drop)),
            on_act,
        ))
}

#[derive(IntoElement)]
struct Form {
    add: AddRepo,
    theme: Theme,
    on_act: OnAct,
}

impl RenderOnce for Form {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { add, theme, on_act } = self;
        let mut field =
            |id: &'static str, label: &'static str, value: &str, typed: fn(String) -> Act| {
                let on_type = Rc::clone(&on_act);
                let state = bound_input(
                    id,
                    SharedString::from(value.to_owned()),
                    move |text, window, cx| on_type(typed(text.to_owned()), window, cx),
                    window,
                    cx,
                );

                TextField::new(&state, label, &theme)
                    .code()
                    .disabled(add.sending)
            };
        let name = field("settings-repo-name", "Name", &add.name, Act::AddName);
        let url = field("settings-repo-url", "Clone URL", &add.url, Act::AddUrl);

        div()
            .flex()
            .flex_col()
            .gap(space_px(space::S8))
            .py(space_px(space::S12))
            .child(name)
            .child(url)
            .child(
                div()
                    .flex()
                    .gap(space_px(space::S8))
                    .child(
                        button(
                            "settings-repo-send",
                            "Register",
                            &theme,
                            (SETTINGS_REPO_ADD, Act::AddRepo),
                            &on_act,
                        )
                        .disabled(!add.ready()),
                    )
                    .when(add.sending, |line| {
                        line.child(
                            ink(&theme, text::CAPTION, Token::InkMuted).child("Cloning the repo."),
                        )
                    }),
            )
    }
}

pub(super) fn body(pane: &SettingsPane, theme: &Theme, on_act: &OnAct) -> Div {
    let form = pane.add_form().cloned();
    let toggle = if form.is_some() { "Cancel" } else { "Add repo" };
    let rows = pane.repo_rows();
    let none = (pane.loaded() && rows.is_empty())
        .then(|| ink(theme, text::LABEL, Token::InkMuted).child("No repo is registered."));

    div()
        .flex()
        .flex_col()
        .children(
            pane.duplicate_repo()
                .map(|found| duplicate(found, theme, on_act)),
        )
        .children(rows.into_iter().map(|repo| row(repo, theme, on_act)))
        .children(none)
        .child(div().flex().py(space_px(space::S12)).child(button(
            "settings-repo-form",
            toggle,
            theme,
            (SETTINGS_REPO_FORM, Act::ToggleAdd),
            on_act,
        )))
        .children(form.map(|add| Form {
            add,
            theme: theme.clone(),
            on_act: Rc::clone(on_act),
        }))
}
