//! The browser or the artifacts in a window of their own, drawn from this window's `Shell`.

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, FontFeatures,
    InteractiveElement as _, IntoElement as _, KeyDownEvent, ParentElement as _, Render,
    Styled as _, WeakEntity, Window, WindowBounds, WindowDecorations, WindowHandle, WindowId,
    WindowOptions, div, px, rgb, size,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::Token;
use ob_gui_api::metrics::{size as sizes, space, text};

use super::{Shell, artifacts_host, browser_host, key_of, split_view};
use crate::fonts::Typeset as _;
use crate::sides::{Content, Side, Sides};
use crate::title_bar::TitleBar;
use crate::{icon, kit};

const WIDTH: f32 = 900.0;
const HEIGHT: f32 = 700.0;

/// A panel that can leave the column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Panel {
    Browser,
    Artifacts,
}

impl Panel {
    const ALL: [Self; 2] = [Self::Browser, Self::Artifacts];

    pub(super) const fn of(content: Content) -> Option<Self> {
        match content {
            Content::Browser => Some(Self::Browser),
            Content::Artifacts => Some(Self::Artifacts),
            Content::Claude
            | Content::Diff
            | Content::Shell
            | Content::Editor
            | Content::Turns
            | Content::Inbox
            | Content::Tasks
            | Content::Findings
            | Content::KeyChanges
            | Content::Ci
            | Content::Requests
            | Content::Proposals
            | Content::Plan
            | Content::Feedback => None,
        }
    }

    pub(super) const fn content(self) -> Content {
        match self {
            Self::Browser => Content::Browser,
            Self::Artifacts => Content::Artifacts,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Popout {
    /// Where closing the window puts the panel back.
    side: Side,
    /// None until the window opens.
    window: Option<AnyWindowHandle>,
    width: f32,
}

#[derive(Debug, Default)]
pub(super) struct Popouts {
    browser: Option<Popout>,
    artifacts: Option<Popout>,
    /// The window the panels left.
    home: Option<AnyWindowHandle>,
}

impl Popouts {
    const fn get(&self, panel: Panel) -> Option<Popout> {
        match panel {
            Panel::Browser => self.browser,
            Panel::Artifacts => self.artifacts,
        }
    }

    const fn slot(&mut self, panel: Panel) -> &mut Option<Popout> {
        match panel {
            Panel::Browser => &mut self.browser,
            Panel::Artifacts => &mut self.artifacts,
        }
    }
}

pub(super) const fn out(shell: &Shell, panel: Panel) -> bool {
    shell.popouts.get(panel).is_some()
}

/// The sides to keep for the next start, which opens with every panel in its column.
pub(super) fn saved_sides(shell: &Shell) -> Sides {
    Panel::ALL
        .into_iter()
        .fold(shell.diff.column.sides, |sides, panel| {
            shell
                .popouts
                .get(panel)
                .map_or(sides, |popout| sides.picked(popout.side, panel.content()))
        })
}

/// What a closing side may take back: never a panel that has its own window.
pub(super) fn in_column(shell: &Shell, before: Option<Content>) -> Option<Content> {
    before.filter(|&content| Panel::of(content).is_none_or(|panel| !out(shell, panel)))
}

/// Runs `act` in the main window and brings it forward, for what only that window draws.
pub(super) fn at_home(
    shell: &mut Shell,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
    act: impl FnOnce(&mut Shell, &mut Window, &mut Context<'_, Shell>) + 'static,
) {
    let here = window.window_handle();
    let Some(home) = shell.popouts.home.filter(|&home| home != here) else {
        act(shell, window, cx);
        return;
    };
    let weak = cx.weak_entity();
    cx.defer(move |cx| {
        let _closed = home.update(cx, |_, window, cx| {
            window.activate_window();
            let _gone = weak.update(cx, |shell, cx| act(shell, window, cx));
        });
    });
}

/// The width of the window that draws `content`, once it has left the column.
pub(super) fn width(shell: &Shell, content: Content) -> Option<f32> {
    let popout = shell.popouts.get(Panel::of(content)?)?;
    Some(popout.width)
}

/// Takes the panel off its side and opens its window.
pub(super) fn move_out(
    shell: &mut Shell,
    panel: Panel,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let sides = shell.diff.column.sides;
    let Some(side) = sides.side_of(panel.content()) else {
        return;
    };
    shell.popouts.home = Some(window.window_handle());
    *shell.popouts.slot(panel) = Some(Popout {
        side,
        window: None,
        width: WIDTH,
    });
    shell.diff.column.enlarged = None;
    shell.diff.column.blur();
    split_view::set_sides(shell, sides.picked(side, sides.restored(None)), cx);
    rehome(shell, panel);
    window.focus(&shell.window.focus, cx);
    cx.notify();

    // opening draws the window at once, which reads this shell
    let weak = cx.weak_entity();
    cx.defer(move |cx| open(&weak, panel, cx));
}

/// Brings the panel's window forward. False while the panel is in the column.
pub(super) fn raise(shell: &Shell, panel: Panel, cx: &mut Context<'_, Shell>) -> bool {
    let Some(popout) = shell.popouts.get(panel) else {
        return false;
    };
    if let Some(window) = popout.window {
        let _closed = window.update(cx, |_, window, _| window.activate_window());
    }
    true
}

/// A side that shows the panel again takes it back from its window.
pub(super) fn sync(shell: &mut Shell, cx: &mut Context<'_, Shell>) {
    for panel in Panel::ALL {
        let sides = shell.diff.column.sides;
        // the plan is read by the artifacts reader, so it takes the window back too
        let read = panel == Panel::Artifacts && sides.shows(Content::Plan);
        if !read && !sides.shows(panel.content()) {
            continue;
        }
        let Some(popout) = shell.popouts.slot(panel).take() else {
            continue;
        };
        rehome(shell, panel);
        if let Some(window) = popout.window {
            cx.defer(move |cx| {
                let _closed = window.update(cx, |_, window, _| window.remove_window());
            });
        }
    }
}

/// The browser's controls belong to the window that made them.
fn rehome(shell: &mut Shell, panel: Panel) {
    if panel == Panel::Browser {
        browser_host::rehome(shell);
    }
}

/// The user closed the window: the panel returns to its side.
fn returned(shell: &mut Shell, panel: Panel, closed: WindowId, cx: &mut Context<'_, Shell>) {
    let Some(popout) = shell.popouts.get(panel).filter(|popout| {
        popout
            .window
            .is_none_or(|window| window.window_id() == closed)
    }) else {
        return;
    };
    *shell.popouts.slot(panel) = None;
    rehome(shell, panel);
    let sides = shell.diff.column.sides.picked(popout.side, panel.content());
    split_view::set_sides(shell, sides, cx);
    shell.diff.column.reveal(popout.side);
    cx.notify();
}

fn open(shell: &WeakEntity<Shell>, panel: Panel, cx: &mut App) {
    let Some(shell) = shell.upgrade() else {
        return;
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(WIDTH), px(HEIGHT)),
            cx,
        ))),
        app_id: Some(icon::APP_ID.to_owned()),
        window_decorations: Some(WindowDecorations::Client),
        ..gpui_component::TitleBar::window_options()
    };
    let for_window = shell.clone();
    let opening = cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| PanelWindow::new(&for_window, panel, window, cx));
        cx.new(|cx| gpui_component::Root::new(view, window, cx))
    });

    let shell = shell.downgrade();
    cx.spawn(async move |cx| {
        let opened = opening.await;
        let _gone = shell.update(cx, |shell, cx| opened_as(shell, panel, opened, cx));
    })
    .detach();
}

fn opened_as<V: 'static>(
    shell: &mut Shell,
    panel: Panel,
    opened: gpui::Result<WindowHandle<V>>,
    cx: &mut Context<'_, Shell>,
) {
    match opened {
        Ok(window) => {
            if let Some(popout) = shell.popouts.slot(panel) {
                popout.window = Some(window.into());
            }
        }
        Err(why) => {
            shell.report(format!("Could not open a window: {why}"));
            if let Some(popout) = shell.popouts.slot(panel).take() {
                let sides = shell.diff.column.sides.picked(popout.side, panel.content());
                split_view::set_sides(shell, sides, cx);
            }
            cx.notify();
        }
    }
}

struct PanelWindow {
    shell: WeakEntity<Shell>,
    panel: Panel,
}

impl PanelWindow {
    fn new(
        shell: &Entity<Shell>,
        panel: Panel,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        cx.observe(shell, |_, _, cx| cx.notify()).detach();
        cx.observe_release_in(shell, window, |_, _, window, _| window.remove_window())
            .detach();
        let closed = window.window_handle().window_id();
        cx.on_release(move |view, cx| {
            let shell = view.shell.clone();
            let panel = view.panel;
            cx.defer(move |cx| {
                let _gone = shell.update(cx, |shell, cx| returned(shell, panel, closed, cx));
            });
        })
        .detach();

        Self {
            shell: shell.downgrade(),
            panel,
        }
    }
}

impl Render for PanelWindow {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> impl gpui::IntoElement {
        let panel = self.panel;
        self.shell
            .update(cx, |shell, cx| draw(shell, panel, window, cx))
            .unwrap_or_else(|_| div().into_any_element())
    }
}

fn draw(
    shell: &mut Shell,
    panel: Panel,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> AnyElement {
    if let Some(popout) = shell.popouts.slot(panel) {
        popout.width = f32::from(window.viewport_size().width);
    }
    if panel == Panel::Browser {
        browser_host::sync(shell, window, cx);
    }
    let ws = shell.controller.workspaces().focused().map(str::to_owned);
    let label = panel.content().label();
    let title = ws
        .as_ref()
        .map_or_else(|| label.to_owned(), |ws| format!("{label} · {ws}"));
    window.set_window_title(&title);
    let body = ws.map(|ws| match panel {
        Panel::Browser => browser_host::area(shell, &ws, cx),
        Panel::Artifacts => artifacts_host::area(shell, &ws, cx),
    });
    let heading = div()
        .flex_1()
        .w_0()
        .min_w_0()
        .truncate()
        .px(px(f32::from(space::S8)))
        .child(title);

    div()
        .size_full()
        .typeset(text::LABEL)
        .font_features(FontFeatures::disable_ligatures())
        .flex()
        .flex_col()
        .track_focus(&shell.window.focus)
        .key_context(kit::CONTEXT)
        .on_key_down(cx.listener(move |shell, event: &KeyDownEvent, window, cx| {
            let typed = event.keystroke.key_char.as_deref();
            let key = key_of(&event.keystroke);
            let page = panel == Panel::Browser
                && browser_host::comments_view::popped_key(shell, &key, typed, window, cx);
            if page || artifacts_host::comments_view::popped_key(shell, &key, typed, cx) {
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .bg(rgb(shell.launched.theme.color(Token::Deck).hex()))
        .text_color(rgb(shell.launched.theme.color(Token::Ink).hex()))
        .child(
            TitleBar::new(Vec::new(), 0, &shell.launched.theme).focused(
                div()
                    .flex()
                    .flex_1()
                    .h(px(f32::from(sizes::TITLE_BAR)))
                    .items_center()
                    .pl(px(f32::from(space::S8)))
                    .child(Icon::new(panel.content().icon()).with_size(px(f32::from(sizes::ICON))))
                    .child(heading),
            ),
        )
        .child(div().flex_1().min_h_0().children(body))
        .into_any_element()
}
