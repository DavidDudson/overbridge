//! The artifacts side's window glue.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use gpui_component::text::TextView;
use ob_gui_api::Token;
use ob_gui_api::metrics::{space, text};
use ob_gui_views::{FetchError, ViewKey};

use super::{PAD, Shell, split_view};
use crate::artifacts::Model;
use crate::controls::button::{Button, Variant};
use crate::fonts::{self, Typeset as _};
use crate::screens::Screen;
use crate::sides::{Content, Side};
use crate::tab_strip::{TabItem, TabStrip};

#[derive(Default)]
pub(super) struct ArtifactsHost {
    model: Model,
    /// What the artifacts side replaced, to put back when it closes.
    replaced: Option<Content>,
    scroll: ScrollHandle,
}

fn drawn(shell: &Shell, ws: &str) -> Option<Side> {
    split_view::drawn_sides(shell, ws)
        .into_iter()
        .find(|&side| shell.diff_column.sides.of(side) == Content::Artifacts)
}

/// Reads what the focused workspace and scope ask for. Cheap when nothing changed.
pub(super) fn sync(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let focused = shell.controller.workspaces().focused().map(str::to_owned);
    if let Some(key) = shell.artifacts.model.focus(focused.as_deref()) {
        shell.read_view(key, cx);
    }
    if focused.is_some_and(|ws| drawn(shell, &ws).is_some())
        && let Some(key) = shell.artifacts.model.wanted_text()
    {
        shell.read_view(key, cx);
    }
}

pub(super) fn wants(shell: &Shell, key: &ViewKey) -> bool {
    matches!(key, ViewKey::Artifact(..)) || shell.artifacts.model.list_key().as_ref() == Some(key)
}

pub(super) fn stale(shell: &Shell, ws: Option<&str>, cx: &Context<'_, Shell>) {
    if let Some(key) = shell.artifacts.model.stale(ws) {
        shell.read_view(key, cx);
    }
}

/// True when the read changed what is on screen.
pub(super) fn read(shell: &mut Shell, key: &ViewKey, body: &Result<String, FetchError>) -> bool {
    if !matches!(key, ViewKey::Artifacts(_) | ViewKey::Artifact(..)) {
        return false;
    }
    let body = body.as_deref().map_err(ToString::to_string);
    shell.artifacts.model.apply(key, body)
}

pub(super) fn toggle(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    let Some(sides) = split_view::split_sides(shell) else {
        shell.notice = Some("Widen the window to read artifacts".to_owned());
        cx.notify();
        return;
    };
    let shown = drawn(shell, &ws);
    let (side, content) = match (shown, sides.side_of(Content::Artifacts)) {
        (Some(side), _) => (side, sides.restored(shell.artifacts.replaced)),
        (None, Some(side)) => (side, Content::Artifacts),
        (None, None) => (sides.beside_agent(), Content::Artifacts),
    };
    if sides.of(side) != Content::Artifacts {
        shell.artifacts.replaced = Some(sides.of(side));
    }
    shell.diff_column.sides = sides.picked(side, content);
    shell.diff_column.reveal(side);
    shell.diff_column.blur();
    shell.save_layout(cx);
    if content == Content::Artifacts {
        window.focus(&shell.focus, cx);
    } else {
        shell.focus_tab(window, cx);
    }
    cx.notify();
}

/// Alt-O, which does nothing off the agent screen or under a tab.
pub(super) fn chord(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if shell.controller.screen() == Screen::Fleet && shell.open_tab().is_none() {
        toggle(shell, window, cx);
    }
}

/// The title bar button, while the shown workspace has artifacts or the side is open.
pub(super) fn button(shell: &Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let ws = shell.controller.workspaces().focused()?;
    let count = shell.artifacts.model.count();
    let shown = drawn(shell, ws).is_some();
    if shell.controller.screen() != Screen::Fleet || (count == 0 && !shown) {
        return None;
    }
    let weak = cx.weak_entity();
    let button = Button::new(
        "title-artifacts",
        format!("Artifacts {count}"),
        &shell.theme,
    )
    .on_click(move |_, window, cx| {
        let _gone = weak.update(cx, |shell, cx| toggle(shell, window, cx));
    });

    Some(button.into_any_element())
}

fn act(
    cx: &Context<'_, Shell>,
    id: &'static str,
    label: &'static str,
    shell: &Shell,
    run: impl Fn(&mut Shell, &mut Window, &mut Context<'_, Shell>) + 'static,
) -> Button {
    let weak = cx.weak_entity();
    Button::new(id, label, &shell.theme)
        .variant(Variant::Ghost)
        .on_click(move |_, window, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                run(shell, window, cx);
                cx.notify();
            });
        })
}

fn bar(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let model = &shell.artifacts.model;
    let (all, source) = (model.all(), model.as_source());
    let scope = if all {
        "All workspaces"
    } else {
        "This workspace"
    };
    let form = if source { "Source" } else { "Rendered" };
    let path = model
        .row()
        .and_then(|row| row.path.clone().map(|path| (row.ws.clone(), path)));
    let edit = path.map(|(ws, path)| {
        act(
            cx,
            "artifacts-edit",
            "Open in editor",
            shell,
            move |shell, window, cx| {
                let own = shell.controller.workspaces().focused().map(str::to_owned);
                let place = if ws == "@root" { own } else { Some(ws.clone()) };
                if let Some(place) = place {
                    shell.edit_path(&place, (path.as_ref(), None), window, cx);
                }
            },
        )
    });

    div()
        .flex()
        .flex_wrap()
        .gap(px(f32::from(space::S4)))
        .child(act(
            cx,
            "artifacts-scope",
            scope,
            shell,
            move |shell, _, _| {
                shell.artifacts.model.set_all(!all);
            },
        ))
        .child(act(
            cx,
            "artifacts-form",
            form,
            shell,
            move |shell, _, _| {
                shell.artifacts.model.set_as_source(!source);
            },
        ))
        .children(edit)
        .into_any_element()
}

fn tabs(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let model = &shell.artifacts.model;
    let items = model
        .rows()
        .iter()
        .map(|row| {
            TabItem::new(if model.all() {
                format!("{} · {}", row.ws, row.title)
            } else {
                row.title.clone()
            })
        })
        .collect();
    let weak = cx.weak_entity();

    TabStrip::new("artifact-tabs", items, model.index(), &shell.theme)
        .on_select(move |index, _, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                shell.artifacts.model.pick(index);
                shell.artifacts.scroll.set_offset(gpui::Point::default());
                cx.notify();
            });
        })
        .into_any_element()
}

fn muted(shell: &Shell, what: &'static str) -> gpui::Div {
    div()
        .p(px(PAD))
        .flex()
        .flex_col()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .text_color(rgb(shell.theme.color(Token::InkMuted).hex()))
        .child(what)
}

fn document(shell: &Shell) -> AnyElement {
    let model = &shell.artifacts.model;
    let Some((row, body)) = model.row().zip(model.text()) else {
        let why = if model.failed_text() {
            "Artifact unavailable"
        } else {
            "Loading artifact"
        };
        return muted(shell, why).into_any_element();
    };
    let body = body.to_owned();
    // plain text would lose its line breaks as markdown
    let kind = row.path.as_deref().map(std::path::Path::new);
    let plain = kind
        .and_then(std::path::Path::extension)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"));
    let content = if model.as_source() || plain {
        div()
            .font_family(fonts::MONO)
            .child(body)
            .into_any_element()
    } else {
        let id = gpui::SharedString::from(format!("artifact-{}-{}", row.ws, row.id));
        TextView::markdown(id, body)
            .selectable(true)
            .on_link_click(|url, _, _, cx| {
                if crate::thread::message::web(url) {
                    cx.open_url(url);
                }
            })
            .into_any_element()
    };

    div()
        .id("artifact-document")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&shell.artifacts.scroll)
        .p(px(PAD))
        .typeset(text::READING)
        .text_color(rgb(shell.theme.color(Token::InkBright).hex()))
        .child(content)
        .into_any_element()
}

fn empty(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.weak_entity();
    let ws = ws.to_owned();
    let open = Button::new("artifacts-open-file", "Open a file", &shell.theme).on_click(
        move |_, window, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                let folder = shell.root.join(&ws);
                shell.start_editor(&ws, (&folder, None), window, cx);
            });
        },
    );

    muted(shell, "No artifacts yet")
        .child(open)
        .into_any_element()
}

/// The side's body: the scope bar, a tab per artifact and the picked one.
pub(super) fn area(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let model = &shell.artifacts.model;
    let body = match model.failure() {
        Some(why) => {
            crate::lines_view::fault(&format!("{ws}: artifacts: {why}"));
            muted(shell, "Artifacts unavailable").into_any_element()
        }
        None if model.loading() => muted(shell, "Loading artifacts").into_any_element(),
        None if model.rows().is_empty() => empty(shell, ws, cx),
        None => div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(tabs(shell, cx))
            .child(document(shell))
            .into_any_element(),
    };
    let weak = cx.weak_entity();

    div()
        .size_full()
        .flex()
        .flex_col()
        .capture_any_mouse_down(move |_, window, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                shell.diff_column.blur();
                window.focus(&shell.focus, cx);
            });
        })
        .child(bar(shell, cx))
        .child(body)
        .into_any_element()
}
