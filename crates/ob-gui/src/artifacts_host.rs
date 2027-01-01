//! The artifacts side's window glue.

use gpui::{
    AnyElement, ClipboardItem, Context, Div, InteractiveElement as _, IntoElement as _,
    ParentElement as _, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window,
    deferred, div, px, rgb,
};
use gpui_component::text::TextView;
use ob_gui_api::control_ids::{
    ARTIFACTS_COPY_LINK, ARTIFACTS_EDITOR, ARTIFACTS_FOLD, ARTIFACTS_OPEN_FILE,
    ARTIFACTS_OPEN_LINK, ARTIFACTS_PASTE, ARTIFACTS_PLAY, ARTIFACTS_PROBLEM, ARTIFACTS_SCOPE,
    ARTIFACTS_SELECT, ARTIFACTS_SOURCE, ARTIFACTS_TAB, ControlId, HEADER_ARTIFACTS, HEADER_PLAN,
};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_diff::CodeRef;
use ob_gui_views::{FetchError, PlanApprovals, ViewKey, artifact_link_call};
use ob_proto::gui::{ArtifactCategory, ArtifactKind, ArtifactLine, ArtifactRow};

use super::popout_host::{self, Panel};
use super::{Cover, Overlay, PAD, Shell, content_host, header_row, split_view, view_mode_host};
use crate::artifact_comments::Comments;
use crate::artifacts::Model;
use crate::click_log::Press as _;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::IconButton;
use crate::controls::view_header::{Control, ViewHeader, segments_width};
use crate::fonts::{self, Typeset as _};
use crate::lucide::Lucide;
use crate::overlays::context_menu::{Entry, Item};
use crate::overlays::surface;
use crate::screens::Screen;
use crate::sides::{Content, Side};
use crate::tab_strip::{TabItem, TabStrip};

#[path = "artifact_comments_view.rs"]
pub(super) mod comments_view;
#[path = "artifact_plan_view.rs"]
pub(super) mod plan_view;

#[derive(Default)]
pub(super) struct ArtifactsHost {
    model: Model,
    pub(super) comments: Comments,
    plans: PlanApprovals,
    /// What the artifacts side replaced, to put back when it closes.
    replaced: Option<Content>,
    scroll: ScrollHandle,
    hover: Hover,
}

/// Where the pointer is; the list shows while it is over either.
#[derive(Clone, Copy, Default)]
struct Hover {
    icon: bool,
    list: bool,
}

/// The id of the artifact shown.
#[cfg(test)]
pub(super) fn picked(shell: &Shell) -> Option<String> {
    shell.artifacts.model.row().map(|row| row.id.clone())
}

fn drawn(shell: &Shell, ws: &str) -> Option<Side> {
    split_view::drawn_sides(shell, ws)
        .into_iter()
        .find(|&side| shell.diff.column.sides.of(side).reads())
}

fn showing(shell: &Shell, ws: &str, content: Content) -> bool {
    drawn(shell, ws).is_some_and(|side| shell.diff.column.sides.of(side) == content)
}

/// Reads what the focused workspace and scope ask for. Cheap when nothing changed.
pub(super) fn sync(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let focused = shell.controller.workspaces().focused().map(str::to_owned);
    let moved = shell.artifacts.model.focus(focused.as_deref());
    // a list removed under the pointer never hears that it left
    let gone = moved.is_some()
        || shell.controller.screen() != Screen::Fleet
        || shell.artifacts.model.own().next().is_none();
    if let Some(key) = moved {
        shell.read_view(key, cx);
    }
    if gone {
        shell.artifacts.hover = Hover::default();
    }
    let plan = shell.diff.column.sides.shows(Content::Plan);
    shell.artifacts.model.set_plans_only(plan);
    plan_view::show_waiting(shell);
    let out = popout_host::out(shell, Panel::Artifacts);
    if focused.is_some_and(|ws| out || drawn(shell, &ws).is_some())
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
pub(super) fn read(
    shell: &mut Shell,
    key: &ViewKey,
    body: &Result<String, FetchError>,
    cx: &mut Context<'_, Shell>,
) -> bool {
    if !matches!(key, ViewKey::Artifacts(_) | ViewKey::Artifact(..)) {
        return false;
    }
    let body = body.as_deref().map_err(ToString::to_string);
    let changed = shell.artifacts.model.apply(key, body);
    // a comment being written holds its plan on screen
    let commenting = shell.artifacts.model.row().is_some_and(|row| {
        let id = (row.ws.clone(), row.id.clone());
        shell.artifacts.comments.unsent(&id) > 0 || shell.artifacts.comments.draft(&id).is_some()
    });
    if !commenting {
        shell.artifacts.model.follow_plans();
    }
    // gpui keeps a picture loaded from a path until told to drop it
    for path in shell.artifacts.model.take_rewritten() {
        gpui::ImageSource::from(std::path::PathBuf::from(path)).remove_asset(cx);
    }
    changed
}

pub(super) fn toggle(
    shell: &mut Shell,
    content: Content,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    // the window of the artifacts comes back to its side to show the plan
    if content == Content::Artifacts && popout_host::raise(shell, Panel::Artifacts, cx) {
        return;
    }
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    let Some(sides) = split_view::split_sides(shell) else {
        let what = content.label().to_lowercase();
        shell.reports.notice = Some(format!("Widen the window to read the {what}"));
        cx.notify();
        return;
    };
    let reading = [Content::Artifacts, Content::Plan]
        .into_iter()
        .find_map(|reader| sides.side_of(reader));
    let (side, next) = match (
        showing(shell, &ws, content),
        sides.side_of(content),
        reading,
    ) {
        (true, Some(side), _) => (
            side,
            sides.restored(popout_host::in_column(shell, shell.artifacts.replaced)),
        ),
        (_, Some(side), _) | (_, None, Some(side)) => (side, content),
        (_, None, None) => (sides.beside_agent(), content),
    };
    if !sides.of(side).reads() {
        shell.artifacts.replaced = Some(sides.of(side));
    }
    shell.diff.column.sides = sides.picked(side, next);
    shell.artifacts.model.set_plans_only(next == Content::Plan);
    shell.diff.column.reveal(side);
    shell.diff.column.blur();
    popout_host::sync(shell, cx);
    shell.save_layout(cx);
    if next == content {
        window.focus(&shell.window.focus, cx);
    } else {
        shell.focus_tab(window, cx);
    }
    cx.notify();
}

/// Alt-O, which does nothing off the agent screen or under a tab.
pub(super) fn chord(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if shell.controller.screen() == Screen::Fleet && shell.open_tab().is_none() {
        toggle(shell, Content::Artifacts, window, cx);
    }
}

/// The header's plan icon: closes the Plan side, unless something lies over it.
fn press_plan(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let peeking = shell
        .controller
        .workspaces()
        .focused()
        .is_some_and(|ws| shell.diff.over.peek.state.open(ws).is_some());
    if peeking || shell.layers.overlay != Overlay::None {
        show_plan(shell, window, cx);
    } else {
        toggle(shell, Content::Plan, window, cx);
    }
}

/// Brings the Plan side up, leaving it where it is when it already shows.
pub(super) fn show_plan(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.layers.cover = Cover::None;
    shell.diff.column.enlarged = None;
    let ws = shell.controller.workspaces().focused().map(str::to_owned);
    if let Some(ws) = &ws {
        content_host::uncover(shell, ws, cx);
    }
    if ws.is_some_and(|ws| !showing(shell, &ws, Content::Plan)) {
        toggle(shell, Content::Plan, window, cx);
    } else {
        shell.artifacts.model.pick_current_plan();
        window.focus(&shell.window.focus, cx);
        cx.notify();
    }
}

/// How many plans of `ws` wait for approval.
pub(super) fn plans_waiting(shell: &Shell, ws: &str) -> usize {
    usize::from(shell.artifacts.plans.waiting_in().contains(ws))
}

/// The workspace header's icons of the reader: the plan's, then the artifacts'.
pub(super) fn header_buttons(shell: &Shell, cx: &Context<'_, Shell>) -> [Option<AnyElement>; 2] {
    [plan_button(shell, cx), button(shell, cx)]
}

/// The workspace header's plan icon, while the workspace has a plan.
fn plan_button(shell: &Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let ws = shell.controller.workspaces().focused()?;
    if shell.controller.screen() != Screen::Fleet {
        return None;
    }
    shell
        .artifacts
        .model
        .own()
        .find(|row| row.kind == ArtifactKind::Plan)?;
    let weak = cx.weak_entity();
    let button = IconButton::new(
        "header-plan",
        Content::Plan.icon(),
        "Plan",
        &shell.launched.theme,
    )
    .on(showing(shell, ws, Content::Plan))
    .on_press(HEADER_PLAN, move |_, window, cx| {
        let _gone = weak.update(cx, |shell, cx| press_plan(shell, window, cx));
    });

    Some(
        div()
            .debug_selector(|| "header-plan".to_owned())
            .flex_none()
            .self_stretch()
            .flex()
            .items_center()
            .child(button)
            .into_any_element(),
    )
}

/// The workspace header's icon, while the workspace has artifacts. Hovering it lists them.
fn button(shell: &Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let ws = shell.controller.workspaces().focused()?;
    if shell.controller.screen() != Screen::Fleet {
        return None;
    }
    shell.artifacts.model.own().next()?;
    let weak = cx.weak_entity();
    let button = IconButton::new(
        "header-artifacts",
        Lucide::Artifacts,
        "Artifacts",
        &shell.launched.theme,
    )
    .on(showing(shell, ws, Content::Artifacts))
    .untipped()
    .on_press(HEADER_ARTIFACTS, move |_, window, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            toggle(shell, Content::Artifacts, window, cx);
        });
    });
    let Hover { icon, list: over } = shell.artifacts.hover;
    let open = (icon || over).then(|| {
        div()
            .absolute()
            .top_full()
            .right_0()
            .child(deferred(list(shell, cx)).with_priority(1))
    });
    let weak = cx.weak_entity();

    Some(
        div()
            .id("header-artifacts-hover")
            .debug_selector(|| "header-artifacts".to_owned())
            .relative()
            .flex_none()
            .self_stretch()
            .flex()
            .items_center()
            .on_hover(move |&over, _, cx| {
                let _gone = weak.update(cx, |shell, cx| {
                    shell.artifacts.hover.icon = over;
                    cx.notify();
                });
            })
            .child(button)
            .children(open)
            .into_any_element(),
    )
}

fn list(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.weak_entity();
    let model = &shell.artifacts.model;
    let own: Vec<&ArtifactRow> = model.own().collect();
    let rows: Vec<AnyElement> = model
        .lines(own.iter().copied())
        .into_iter()
        .filter_map(|line| match line {
            ArtifactLine::Row(index) => own.get(index).map(|row| entry(shell, row, cx)),
            ArtifactLine::Head {
                category,
                count,
                open,
            } => Some(head(shell, category, head_label(category, count, open), cx)),
        })
        .collect();

    surface(div(), &shell.launched.theme, radius::POPUP)
        .id("artifacts-menu")
        .occlude()
        .w(px(f32::from(size::USAGE_PANEL)))
        .max_h(px(f32::from(size::USAGE_PANEL)))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .p(px(f32::from(space::S4)))
        .typeset(text::LABEL)
        .on_hover(move |&over, _, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                shell.artifacts.hover.list = over;
                cx.notify();
            });
        })
        .children(rows)
        .into_any_element()
}

fn head_label(category: ArtifactCategory, count: usize, open: bool) -> String {
    let mark = if open { '▾' } else { '▸' };
    format!("{mark} {} {count}", category.label())
}

fn head(
    shell: &Shell,
    category: ArtifactCategory,
    label: String,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let weak = cx.weak_entity();
    let selector = format!("artifact-head-{}", category.label());

    div()
        .id(gpui::SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .flex_none()
        .px(px(f32::from(space::S8)))
        .py(px(f32::from(space::S4)))
        .text_color(rgb(shell.launched.theme.color(Token::InkMuted).hex()))
        .clickable(&shell.launched.theme)
        .on_press(ARTIFACTS_FOLD, move |_, _, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                shell.artifacts.model.fold(category);
                cx.notify();
            });
        })
        .child(label)
        .into_any_element()
}

fn entry(shell: &Shell, row: &ArtifactRow, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.weak_entity();
    let id = row.id.clone();
    let selector = format!("artifact-row-{id}");

    div()
        .id(gpui::SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .flex_none()
        .px(px(f32::from(space::S8)))
        .py(px(f32::from(space::S4)))
        .truncate()
        .text_color(rgb(shell.launched.theme.color(Token::Ink).hex()))
        .clickable(&shell.launched.theme)
        .on_press(ARTIFACTS_SELECT, move |_, window, cx| {
            let _gone = weak.update(cx, |shell, cx| open(shell, &id, window, cx));
        })
        .child(row.title.replace(char::is_control, " "))
        .into_any_element()
}

fn open(shell: &mut Shell, id: &str, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.artifacts.hover = Hover::default();
    shell.artifacts.model.pick_own(id);
    shell.artifacts.scroll.set_offset(gpui::Point::default());
    let ws = shell.controller.workspaces().focused();
    if ws.is_some_and(|ws| !showing(shell, ws, Content::Artifacts)) {
        toggle(shell, Content::Artifacts, window, cx);
    }
    cx.notify();
}

fn act(
    cx: &Context<'_, Shell>,
    control: ControlId,
    label: &'static str,
    run: impl Fn(&mut Shell, &mut Window, &mut Context<'_, Shell>) + 'static,
) -> Entry {
    let weak = cx.weak_entity();
    Entry::Item(Item::new(label).on_press(control, move |window, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            run(shell, window, cx);
            cx.notify();
        });
    }))
}

/// The scope, the form and the editor, behind the header's menu.
fn edit_at_home(
    shell: &mut Shell,
    (ws, path): (String, String),
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    popout_host::at_home(shell, window, cx, move |shell, window, cx| {
        shell.edit_path(&ws, (path.as_ref(), None), window, cx);
    });
}

fn settings(shell: &Shell, cx: &Context<'_, Shell>) -> Vec<Entry> {
    let model = &shell.artifacts.model;
    let (all, source) = (model.all(), model.as_source());
    let scope = if all {
        "Show this workspace"
    } else {
        "Show all workspaces"
    };
    let form = if source {
        "Show rendered"
    } else {
        "Show source"
    };
    let path = model
        .row()
        .and_then(|row| row.path.clone().map(|path| (row.ws.clone(), path)));
    let edit = path.map(|(ws, path)| {
        act(
            cx,
            ARTIFACTS_EDITOR,
            "Open in editor",
            move |shell, window, cx| {
                let own = shell.controller.workspaces().focused().map(str::to_owned);
                let place = if ws == "@root" { own } else { Some(ws.clone()) };
                if let Some(place) = place {
                    edit_at_home(shell, (place, path.clone()), window, cx);
                }
            },
        )
    });

    let paste = act(
        cx,
        ARTIFACTS_PASTE,
        "Paste an artifact link",
        |shell, _, cx| {
            paste_link(shell, cx);
        },
    );

    let listing = (!model.plans_only()).then(|| {
        [
            paste,
            act(cx, ARTIFACTS_SCOPE, scope, move |shell, _, _| {
                shell.artifacts.model.set_all(!all);
            }),
        ]
    });

    listing
        .into_iter()
        .flatten()
        .map(Some)
        .chain([
            Some(act(cx, ARTIFACTS_SOURCE, form, move |shell, _, _| {
                shell.artifacts.model.set_as_source(!source);
            })),
            edit,
        ])
        .flatten()
        .collect()
}

/// Registers the claude.ai link on the clipboard with the workspace shown.
fn paste_link(shell: &mut Shell, cx: &mut Context<'_, Shell>) {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    let Some(url) = copied
        .as_deref()
        .map(str::trim)
        .filter(|text| text.starts_with("https://claude.ai/"))
    else {
        shell.reports.notice = Some("Copy an artifact link first".to_owned());
        cx.notify();
        return;
    };
    let pending = match shell.reach.actions.prepare(&artifact_link_call(&ws, url)) {
        Ok(pending) => pending,
        Err(why) => return shell.report(why),
    };
    cx.spawn(async move |this, cx| {
        let sent = cx
            .background_executor()
            .spawn(async move { pending.send() })
            .await;
        this.update(cx, |shell, cx| {
            if let Err(why) = sent {
                shell.report(format!("{ws}: link not added: {why}"));
            }
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

fn pick(shell: &mut Shell, index: usize, cx: &mut Context<'_, Shell>) {
    shell.artifacts.model.pick(index);
    shell.artifacts.scroll.set_offset(gpui::Point::default());
    cx.notify();
}

fn pick_found(shell: &mut Shell, ws: &str, id: &str, cx: &mut Context<'_, Shell>) {
    if let Some(index) = shell.artifacts.model.position(ws, id) {
        pick(shell, index, cx);
    }
}

/// What a tab does when picked.
#[derive(Clone)]
enum TabAct {
    Fold(ArtifactCategory),
    /// By identity: the list can reorder while the menu is open.
    Pick(String, String),
}

fn run_tab(shell: &mut Shell, act: &TabAct, cx: &mut Context<'_, Shell>) {
    match act {
        TabAct::Fold(category) => {
            shell.artifacts.model.fold(*category);
            cx.notify();
        }
        TabAct::Pick(ws, id) => pick_found(shell, ws, id, cx),
    }
}

/// A tab per listed artifact and per folded or automated category, listed in the menu when the
/// tabs do not fit.
fn tabs(shell: &Shell, cx: &Context<'_, Shell>) -> Option<Control> {
    let model = &shell.artifacts.model;
    let picked = model.row().map(|row| (&row.ws, &row.id));
    // the flag says whether the line is a tab too; the menu lists every line
    let rows: Vec<&ArtifactRow> = model.listed().collect();
    let lines: Vec<(String, TabAct, bool, bool)> = model
        .lines(rows.iter().copied())
        .into_iter()
        .filter_map(|line| match line {
            ArtifactLine::Row(index) => {
                let row = rows.get(index)?;
                let title = row.title.replace(char::is_control, " ");
                let title = if model.all() && !model.plans_only() {
                    format!("{} · {title}", row.ws)
                } else {
                    title
                };
                let shown = picked == Some((&row.ws, &row.id));
                Some((
                    title,
                    TabAct::Pick(row.ws.clone(), row.id.clone()),
                    shown,
                    true,
                ))
            }
            // an open category the user came for needs no tab of its own
            ArtifactLine::Head {
                category,
                count,
                open,
            } => Some((
                head_label(category, count, open),
                TabAct::Fold(category),
                false,
                !(open && category.open_at_first()),
            )),
        })
        .collect();
    if lines.is_empty() {
        return None;
    }
    let entries = lines
        .iter()
        .map(|(title, act, shown, _)| {
            let weak = cx.weak_entity();
            let act = act.clone();
            let item = Item::new(title.clone()).checked(*shown);
            Entry::Item(item.on_press(ARTIFACTS_TAB, move |_, cx| {
                let _gone = weak.update(cx, |shell, cx| run_tab(shell, &act, cx));
            }))
        })
        .collect();
    let tabbed: Vec<_> = lines.into_iter().filter(|(.., tab)| *tab).collect();
    let titles: Vec<String> = tabbed.iter().map(|(title, ..)| title.clone()).collect();
    let width = segments_width(&titles);
    let selected = tabbed
        .iter()
        .position(|(_, _, shown, _)| *shown)
        .unwrap_or(usize::MAX);
    let acts: Vec<TabAct> = tabbed.into_iter().map(|(_, act, ..)| act).collect();
    let weak = cx.weak_entity();
    let items = titles.into_iter().map(TabItem::new).collect();
    let inline = TabStrip::new("artifact-tabs", items, selected, &shell.launched.theme)
        .on_press(ARTIFACTS_TAB, move |index, _, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                if let Some(act) = acts.get(index) {
                    run_tab(shell, act, cx);
                }
            });
        })
        .into_any_element();

    Some(Control {
        width,
        inline,
        entries,
    })
}

fn header(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> Div {
    let model = &shell.artifacts.model;
    let content = if model.plans_only() {
        Content::Plan
    } else {
        Content::Artifacts
    };
    let width = shell.side_width(ws, content);
    let tabs = tabs(shell, cx);
    // the picked title stands in for tabs that moved into the menu
    let hint = tabs
        .as_ref()
        .filter(|tabs| tabs.width + f32::from(size::CONTROL_BAR * 2) > width)
        .and_then(|_| model.row())
        .map(|row| row.title.replace(char::is_control, " "));
    let header = ViewHeader {
        controls: tabs
            .into_iter()
            .chain(comments_view::pick_control(shell, cx))
            .collect(),
        menu: settings(shell, cx),
        hint,
        ..ViewHeader::default()
    };

    header.draw(&shell.launched.theme, width, |entries| {
        header_row::more(shell, "artifacts", entries, cx)
    })
}

fn muted(shell: &Shell, what: &'static str) -> Div {
    div()
        .p(px(PAD))
        .flex()
        .flex_col()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .text_color(rgb(shell.launched.theme.color(Token::InkMuted).hex()))
        .child(what)
}

/// Rendered markdown, its links opening in the browser.
fn markdown(id: String, body: String, selectable: bool) -> AnyElement {
    TextView::markdown(gpui::SharedString::from(id), body)
        .selectable(selectable)
        .on_link_click(|url, _, _, cx| {
            if crate::thread::message::web(url) {
                cx.open_url(url);
            }
        })
        .into_any_element()
}

fn document(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let model = &shell.artifacts.model;
    if let Some((row, url)) = model.row().and_then(|row| Some((row, row.url.as_deref()?))) {
        return link(shell, &row.title, url);
    }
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
    let source = model.as_source() || plain;
    let id = format!("artifact-{}-{}", row.ws, row.id);
    let blocked = comments_view::document(shell, &body, cx, |index, block| {
        if source {
            div()
                .font_family(fonts::MONO)
                .child(block.to_owned())
                .into_any_element()
        } else {
            markdown(format!("{id}-{index}"), block.to_owned(), false)
        }
    });
    let content = blocked.unwrap_or_else(|| {
        if source {
            div()
                .font_family(fonts::MONO)
                .child(body)
                .into_any_element()
        } else {
            markdown(id.clone(), body, true)
        }
    });
    let media = row
        .path
        .as_deref()
        .and_then(|path| media(path, &shell.launched.theme));

    div()
        .id("artifact-document")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&shell.artifacts.scroll)
        .p(px(PAD))
        .typeset(text::READING)
        .text_color(rgb(shell.launched.theme.color(Token::InkBright).hex()))
        .children(problems(shell, row, cx))
        .child(content)
        .children(media)
        .into_any_element()
}

fn show_problem(
    shell: &mut Shell,
    ws: String,
    code: CodeRef,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    popout_host::at_home(shell, window, cx, move |shell, window, cx| {
        shell.show_code_or_edit(&ws, code, window, cx);
    });
}

/// The places a failed check named; a press shows one in the diff, or opens its file.
fn problems(shell: &Shell, row: &ArtifactRow, cx: &Context<'_, Shell>) -> Option<Div> {
    let muted = rgb(shell.launched.theme.color(Token::InkMuted).hex());
    let rows = row.problems.iter().enumerate().map(|(index, problem)| {
        let weak = cx.weak_entity();
        let ws = row.ws.clone();
        let code = CodeRef {
            repo: problem.repo.clone(),
            pr: None,
            path: problem.path.clone(),
            old: false,
            lines: usize::try_from(problem.line).ok().map(|line| line..=line),
        };

        div()
            .id(("artifact-problem", index))
            .flex()
            .flex_col()
            .py(px(f32::from(space::S4)))
            .clickable(&shell.launched.theme)
            .child(
                div()
                    .font_family(fonts::MONO)
                    .child(format!("{}:{}", problem.path, problem.line)),
            )
            .child(div().text_color(muted).child(problem.message.clone()))
            .on_press(ARTIFACTS_PROBLEM, move |_, window, cx| {
                let (ws, code) = (ws.clone(), code.clone());
                let _gone = weak.update(cx, |shell, cx| show_problem(shell, ws, code, window, cx));
            })
    });

    (!row.problems.is_empty()).then(|| div().flex().flex_col().mb(px(PAD)).children(rows))
}

/// A claude.ai page, which only a signed-in browser shows: its address and the ways to it.
fn link(shell: &Shell, title: &str, url: &str) -> AnyElement {
    let (open, copy) = (url.to_owned(), url.to_owned());
    let open = Button::new(
        "artifacts-open-link",
        "Open in browser",
        &shell.launched.theme,
    )
    .on_press(ARTIFACTS_OPEN_LINK, move |_, _, cx| {
        if crate::thread::message::web(&open) {
            cx.open_url(&open);
        }
    });
    let copy = Button::new("artifacts-copy-link", "Copy link", &shell.launched.theme).on_press(
        ARTIFACTS_COPY_LINK,
        move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
        },
    );

    div()
        .id("artifact-link")
        .flex_1()
        .min_h_0()
        .p(px(PAD))
        .flex()
        .flex_col()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .typeset(text::READING)
        .text_color(rgb(shell.launched.theme.color(Token::InkBright).hex()))
        .child(title.replace(char::is_control, " "))
        .child(
            div()
                .font_family(fonts::MONO)
                .text_color(rgb(shell.launched.theme.color(Token::InkMuted).hex()))
                .child(url.replace(char::is_control, " ")),
        )
        .child(
            div()
                .flex()
                .gap(px(f32::from(space::S8)))
                .child(open)
                .child(copy),
        )
        .into_any_element()
}

/// A picture drawn under the text, or a button that plays a recording.
fn media(path: &str, theme: &Theme) -> Option<AnyElement> {
    let path = std::path::PathBuf::from(path);
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();

    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" => Some(
            gpui::img(path)
                .id("artifact-image")
                .max_w_full()
                .mt(px(PAD))
                .into_any_element(),
        ),
        "mp4" | "webm" | "mov" => Some(
            div()
                .id("artifact-play")
                .mt(px(PAD))
                .clickable(theme)
                .child("▶ Play recording")
                .on_press(ARTIFACTS_PLAY, move |_, _, cx| cx.open_with_system(&path))
                .into_any_element(),
        ),
        _ => None,
    }
}

fn empty(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.weak_entity();
    let ws = ws.to_owned();
    let open = Button::new("artifacts-open-file", "Open a file", &shell.launched.theme).on_press(
        ARTIFACTS_OPEN_FILE,
        move |_, window, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                let ws = ws.clone();
                popout_host::at_home(shell, window, cx, move |shell, window, cx| {
                    let folder = shell.launched.root.join(&ws);
                    shell.start_editor(&ws, (&folder, None), window, cx);
                });
            });
        },
    );

    let weak = cx.weak_entity();
    let paste = Button::new(
        "artifacts-paste",
        "Paste an artifact link",
        &shell.launched.theme,
    )
    .on_press(ARTIFACTS_PASTE, move |_, _, cx| {
        let _gone = weak.update(cx, paste_link);
    });

    muted(shell, "No artifacts yet")
        .child(open)
        .child(paste)
        .into_any_element()
}

/// The picked artifact's file, or its title when it has none.
pub(super) fn location(shell: &Shell) -> Option<String> {
    shell
        .artifacts
        .model
        .row()
        .map(|row| row.path.clone().unwrap_or_else(|| row.title.clone()))
}

/// The side's body: the header with a tab per artifact, then the picked one.
pub(super) fn area(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let model = &shell.artifacts.model;
    let plan = model.plans_only();
    let body = match model.failure() {
        Some(why) => {
            crate::lines_view::fault(&format!("{ws}: artifacts: {why}"));
            let what = if plan {
                "Plan unavailable"
            } else {
                "Artifacts unavailable"
            };
            muted(shell, what).into_any_element()
        }
        None if model.loading() => {
            let what = if plan {
                "Loading plan"
            } else {
                "Loading artifacts"
            };
            muted(shell, what).into_any_element()
        }
        None if plan && model.listed().next().is_none() => {
            muted(shell, "No plan yet").into_any_element()
        }
        None if model.rows().is_empty() => empty(shell, ws, cx),
        None => div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(document(shell, cx))
            .children(plan_view::bar(shell, cx))
            .children(comments_view::panel(shell, cx))
            .into_any_element(),
    };
    let weak = cx.weak_entity();

    div()
        .size_full()
        .flex()
        .flex_col()
        .capture_any_mouse_down(move |_, window, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                shell.diff.column.blur();
                window.focus(&shell.window.focus, cx);
            });
        })
        .children(
            (popout_host::out(shell, Panel::Artifacts) || view_mode_host::full(shell).is_none())
                .then(|| header(shell, ws, cx)),
        )
        .child(body)
        .into_any_element()
}
