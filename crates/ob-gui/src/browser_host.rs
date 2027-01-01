//! The browser side's window glue: one headless browser a workspace, streamed only while its side is on screen.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Bounds, ClipboardItem, Context, Div, Entity, FocusHandle,
    Focusable as _, ImageFormat, ImageSource, InteractiveElement as _, IntoElement as _,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    ParentElement as _, Pixels, Point, RenderImage, ScrollEvent, SharedString, Stateful,
    Styled as _, StyledImage as _, Subscription, Task, Window, canvas, div, img, px, rgb,
};
use gpui_component::Icon;
use gpui_component::input::{InputEvent, InputState};
use gpui_component::select::SelectEvent;
use ob_browser::{
    BROWSER_TMPDIR, Bridge, Button as PageButton, Cdp, Drive, Emulation, Holder, Launch, MAX_SIDE,
    Modifiers, MouseEvent, MouseKind, Preset, ScreencastConfig, args, normalize_url, socket_path,
    user_socket_dir, window_class,
};
use ob_gui_api::control_ids::{
    BROWSER_ALLOWED, BROWSER_BACK, BROWSER_FORWARD, BROWSER_RELOAD, BROWSER_RESUME, BROWSER_SIZE,
    BROWSER_START, BROWSER_STOP, ControlId,
};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Key, KeyOutcome, Modifiers as ShellModifiers, Pane as _, Size, Theme, Token};
use ob_proto::gui::CheckoutBrowser;

use super::popout_host::{self, Panel};
use super::{PAD, Shell, header_host, key_of, split_view, view_mode_host};
use crate::apps_menu::Toggle;
use crate::browser_panel::{self, AutoOpen, Layout, PageSize, StepState};
use crate::controls::button::Button;
use crate::controls::icon_button::IconButton;
use crate::controls::select::{self, Select};
use crate::controls::text_field::TextField;
use crate::diff_column::Placement;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::page_comments::Pages;
use crate::screens::Screen;
use crate::sides::{Content, Side};

#[path = "page_comments_view.rs"]
pub(super) mod comments_view;

/// How often a streamed page is read while it is on screen.
const PUMP: Duration = Duration::from_millis(33);
const MEMORY_EVERY: Duration = Duration::from_secs(5);
/// A wheel notch reported in lines, in pixels.
const LINE: f32 = 20.0;
/// `OVERBRIDGE_BROWSER_BIN` overrides it, as for `overbridge browser`.
const PROGRAM: &str = "chromium";

#[derive(Default)]
pub(super) struct BrowserHost {
    sessions: BTreeMap<String, Live>,
    auto: AutoOpen,
    /// Why a workspace's browser did not start or exited; not retried until asked.
    failed: BTreeMap<String, String>,
    /// The workspace last seen on screen, kept until the user hides its side.
    last_shown: Option<String>,
    /// Sessions taken out, whose processes end off the window's thread.
    retired: Vec<Live>,
    /// The browsers this window holds for itself and an agent to share.
    holders: BTreeMap<String, Holder>,
    retired_holders: Vec<Holder>,
    recheck: Option<Task<()>>,
    /// A button went down on the page and has not come up.
    pressing: bool,
    /// What the browser side replaced, to put back when it closes.
    replaced: Option<Content>,
    pump: Option<Task<()>>,
    address: Option<(Entity<InputState>, Subscription)>,
    page: Option<FocusHandle>,
    /// The page had the keyboard at the last draw, for the frame's brackets.
    keyboard: bool,
    visibility: Option<Subscription>,
    window_hidden: bool,
    /// Where the page was last painted.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(super) pages: Pages,
    /// The room the side had for the page at the last draw.
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The display the window is on, for half of it.
    screen: (u32, u32),
    /// One size for every workspace, kept with the window's layout.
    pub(super) size: PageSize,
    menu: Option<(Entity<select::State>, Subscription)>,
    custom: Option<(Entity<InputState>, Subscription)>,
}

impl BrowserHost {
    pub(super) fn new(size: PageSize) -> Self {
        Self {
            size,
            ..Self::default()
        }
    }
}

struct Live {
    bridge: Bridge,
    repo: String,
    visible: bool,
    hidden_since: Option<Instant>,
    started: Instant,
    laid: Option<Layout>,
    /// The address bar's last word on where the page is.
    url: String,
    image: Option<Arc<RenderImage>>,
    /// The newest frame handed to the decoder, to decode each one once.
    decoded: Option<Arc<[u8]>>,
    /// One decode at a time, so an older frame never replaces a newer one.
    decoding: bool,
    /// The page's selection, waiting for the next pump to reach the clipboard.
    copied: Option<String>,
    memory_kb: Option<u64>,
    /// As last drawn, to redraw when it changes.
    drive: Drive,
    sampled: Option<Instant>,
    asks: comments_view::Asks,
}

impl Live {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Also sends what the pane queued, such as the stop of a hidden stream.
    fn flush(&mut self) -> Result<(), String> {
        let now = self.now_ms();
        let pumped = self.bridge.pump(now, 0).map_err(|why| why.to_string())?;
        if pumped.copied.is_some() {
            self.copied = pumped.copied;
        }
        self.asks.painted |= pumped.frames > 0;
        self.asks.answers.extend(pumped.answers);

        Ok(())
    }
}

fn focused_workspace(shell: &Shell) -> Option<String> {
    shell.controller.workspaces().focused().map(str::to_owned)
}

/// The side that draws `ws`'s browser now; a full diff covers it.
fn drawn(shell: &Shell, ws: &str) -> Option<Side> {
    (shell.placement(ws) != Placement::Full)
        .then(|| split_view::shows(shell, ws, Content::Browser))
        .flatten()
}

/// Whether the screen is one that draws a workspace's sides.
const fn listed(shell: &Shell) -> bool {
    matches!(shell.controller.screen(), Screen::Fleet | Screen::Armada)
        && shell.open_tab().is_none()
}

fn on_screen(shell: &Shell) -> Option<String> {
    if shell.browser.window_hidden {
        return None;
    }
    if popout_host::out(shell, Panel::Browser) {
        return focused_workspace(shell);
    }
    if shell.screensaver.is_open() || !listed(shell) {
        return None;
    }

    focused_workspace(shell).filter(|ws| drawn(shell, ws).is_some())
}

fn target(shell: &Shell, ws: &str) -> Option<browser_panel::Target> {
    browser_panel::target(shell.header.apps.rows(), ws, &shell.focused_repos())
}

/// Drops what one window made, so the next one to draw the browser makes its own.
pub(super) fn rehome(shell: &mut Shell) {
    let browser = &mut shell.browser;
    browser.visibility = None;
    browser.window_hidden = false;
    browser.keyboard = false;
    browser.address = None;
    browser.menu = None;
    browser.custom = None;
}

/// Called on every draw: streams what is on screen, stops what is not, and opens what became ready.
pub(super) fn sync(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if shell.browser.visibility.is_none() {
        shell.browser.visibility = Some(cx.observe_window_visibility(
            window,
            |shell, visibility, window, cx| {
                shell.browser.window_hidden = !visibility.is_visible();
                sync(shell, window, cx);
                cx.notify();
            },
        ));
    }
    drain_retired(shell, cx);
    let display = window.display(cx).map(|display| display.bounds().size);
    let screen = display.unwrap_or_else(|| window.viewport_size());
    shell.browser.screen = (
        browser_panel::whole(f32::from(screen.width)),
        browser_panel::whole(f32::from(screen.height)),
    );
    if let Some(rows) = shell.header.apps.read() {
        shell
            .browser
            .auto
            .observe(rows, shell.header.apps.browsers());
    }
    open_ready(shell, cx);
    let shown = on_screen(shell);
    note_hide(shell, shown.as_deref());
    stream(shell, shown.as_deref(), cx);
    if let Some(ws) = shown {
        start_ready(shell, &ws);
        fill_address(shell, &ws, window, cx);
        shell.browser.keyboard = shell
            .browser
            .page
            .as_ref()
            .is_some_and(|page| page.is_focused(window));
        shell.browser.last_shown = Some(ws);
        if shell.browser.pump.is_none() {
            shell.browser.pump = Some(pump_task(cx));
        }
    } else {
        shell.browser.pump = None;
        shell.browser.pages.show(None);
    }
}

fn open_ready(shell: &mut Shell, cx: &mut Context<'_, Shell>) {
    let Some(ws) = focused_workspace(shell) else {
        return;
    };
    let Some(sides) = split_view::split_sides(shell) else {
        return;
    };
    if !listed(shell)
        || shell.placement(&ws) == Placement::Full
        || !shell.browser.auto.take(&ws)
        || drawn(shell, &ws).is_some()
        || popout_host::out(shell, Panel::Browser)
    {
        return;
    }
    let side = sides.beside_agent();
    show(shell, side, cx);
}

/// A side taken off the same workspace is the user's hide, by whatever way.
fn note_hide(shell: &mut Shell, shown: Option<&str>) {
    if let Some(ws) = shown {
        shell.browser.auto.shown(ws);
        return;
    }
    let Some(ws) = shell.browser.last_shown.clone() else {
        return;
    };
    if !popout_host::out(shell, Panel::Browser)
        && focused_workspace(shell).as_ref() == Some(&ws)
        && put_away(shell, &ws)
    {
        shell.browser.auto.hidden(&ws);
        shell.browser.last_shown = None;
    }
}

/// The browser lost its side, or the other side was given the whole split.
fn put_away(shell: &Shell, ws: &str) -> bool {
    let Some(sides) = split_view::split_sides(shell) else {
        return false;
    };
    let Some(side) = sides.side_of(Content::Browser) else {
        return true;
    };

    view_mode_host::on(shell, ws).is_none()
        && shell.placement(ws) != Placement::Full
        && !split_view::drawn_sides(shell, ws).contains(&side)
}

fn stream(shell: &mut Shell, shown: Option<&str>, cx: &Context<'_, Shell>) {
    let now = Instant::now();
    let mut left = Vec::new();

    for (ws, live) in &mut shell.browser.sessions {
        let visible = shown == Some(ws.as_str());
        if visible == live.visible {
            continue;
        }
        live.visible = visible;
        live.hidden_since = (!visible).then_some(now);
        live.bridge.pane().shown(visible);
        if let Err(why) = live.flush() {
            left.push((ws.clone(), why));
        } else if !visible {
            let minutes = idle_close_minutes(shell.header.apps.browsers(), ws, &live.repo);
            close_later(minutes, cx);
        }
    }

    for (ws, why) in left {
        lose(shell, &ws, why);
    }
}

fn idle_close_minutes(browsers: &[CheckoutBrowser], ws: &str, repo: &str) -> u32 {
    browser_panel::settings(browsers, ws, repo).idle_close_minutes
}

/// One shot, so a hidden browser costs no timer beyond it.
fn close_later(minutes: u32, cx: &Context<'_, Shell>) {
    if minutes == 0 {
        return;
    }
    let wait = Duration::from_secs(u64::from(minutes).saturating_mul(60));

    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(wait).await;
        let _gone = this.update(cx, |shell, cx| {
            if close_idle(shell) {
                recheck_later(shell, minutes, cx);
            }
            drain_retired(shell, cx);
        });
    })
    .detach();
}

/// One pending re-check at most, for a held browser whose agent has yet to leave.
fn recheck_later(shell: &mut Shell, minutes: u32, cx: &Context<'_, Shell>) {
    if minutes == 0 {
        return;
    }
    let wait = Duration::from_secs(u64::from(minutes).saturating_mul(60));

    shell.browser.recheck = Some(cx.spawn(async move |this, cx| {
        cx.background_executor().timer(wait).await;
        let _gone = this.update(cx, |shell, cx| {
            if close_idle(shell) {
                recheck_later(shell, minutes, cx);
            }
            drain_retired(shell, cx);
        });
    }));
}

/// True while a held browser with no side still waits for its agent to leave.
fn close_idle(shell: &mut Shell) -> bool {
    let browsers = shell.header.apps.browsers();
    let idle: Vec<String> = shell
        .browser
        .sessions
        .iter()
        .filter(|(ws, live)| {
            live.hidden_since.is_some_and(|since| {
                browser_panel::expired(
                    since.elapsed(),
                    idle_close_minutes(browsers, ws, &live.repo),
                )
            })
        })
        .map(|(ws, _)| ws.clone())
        .collect();

    for ws in idle {
        retire(shell, &ws);
    }
    let left: Vec<String> = shell
        .browser
        .holders
        .iter()
        .filter(|(ws, holder)| {
            !shell.browser.sessions.contains_key(*ws) && !holder.agent_attached()
        })
        .map(|(ws, _)| ws.clone())
        .collect();
    for ws in left {
        release_holder(shell, &ws);
    }

    shell
        .browser
        .holders
        .keys()
        .any(|ws| !shell.browser.sessions.contains_key(ws))
}

/// Drops the window's session, and ends a browser the window holds unless an agent is connected to it.
fn retire(shell: &mut Shell, ws: &str) {
    shell
        .browser
        .retired
        .extend(shell.browser.sessions.remove(ws));
    if shell
        .browser
        .holders
        .get(ws)
        .is_some_and(|holder| !holder.agent_attached())
    {
        release_holder(shell, ws);
    }
}

fn release_holder(shell: &mut Shell, ws: &str) {
    let holder = shell.browser.holders.remove(ws);
    if let Some(holder) = &holder {
        holder.unlist();
    }
    shell.browser.retired_holders.extend(holder);
}

/// Ending a browser waits for its processes, so it never runs on the window's thread.
fn drain_retired(shell: &mut Shell, cx: &mut Context<'_, Shell>) {
    for live in shell.browser.retired.drain(..) {
        let Live { bridge, image, .. } = live;
        if let Some(image) = image {
            cx.drop_image(image, None);
        }
        cx.background_spawn(async move { drop(bridge) }).detach();
    }
    for holder in shell.browser.retired_holders.drain(..) {
        cx.background_spawn(async move { drop(holder) }).detach();
    }
}

fn lose(shell: &mut Shell, ws: &str, why: String) {
    retire(shell, ws);
    // the browser is gone or unreachable, whoever is connected
    release_holder(shell, ws);
    shell.report(format!("Browser for {ws}: {why}"));
    shell.browser.failed.insert(ws.to_owned(), why);
}

/// Starts the browser on the running app; with none, the side waits for an address.
fn start_ready(shell: &mut Shell, ws: &str) {
    if shell.browser.sessions.contains_key(ws) || shell.browser.failed.contains_key(ws) {
        return;
    }
    let Some(browser_panel::Target {
        repo,
        url: Some(url),
    }) = target(shell, ws)
    else {
        return;
    };
    if let Some(url) = normalize_url(&url) {
        start(shell, ws, &repo, &url, false);
    }
}

/// `typed`: the user entered `url`, so a browser that is already open must go to it.
fn start(shell: &mut Shell, ws: &str, repo: &str, url: &str, typed: bool) {
    if shell.header.apps.read().is_none()
        || browser_panel::settings(shell.header.apps.browsers(), ws, repo).off
    {
        return;
    }
    match launch(shell, ws, repo, url) {
        Ok((mut live, joined)) => {
            if joined && typed {
                live.bridge.pane().navigate(url);
            }
            shell.browser.failed.remove(ws);
            shell.browser.sessions.insert(ws.to_owned(), live);
        }
        Err(why) => lose(shell, ws, why),
    }
}

/// With `guard.browser-mcp` on, the browser is the one on the workspace's socket, which an agent drives too; the window holds
/// it when nothing else does. The flag says it was already open.
fn connect(
    shell: &mut Shell,
    ws: &str,
    repo: &str,
    list: Vec<String>,
) -> Result<(Bridge, bool), String> {
    let program = std::env::var("OVERBRIDGE_BROWSER_BIN").unwrap_or_else(|_| PROGRAM.to_owned());
    let env = vec![("TMPDIR".to_owned(), BROWSER_TMPDIR.to_owned())];
    let config = ScreencastConfig::default;

    if !shell.header.apps.browser_drive() {
        // one still held for an agent has the profile, and ending it waits for its processes
        if shell.browser.holders.contains_key(ws) {
            release_holder(shell, ws);

            return Err("closing the shared one. Reopen the side".to_owned());
        }

        return Bridge::start(program, list, env, config())
            .map(|bridge| (bridge, false))
            .map_err(|why| why.to_string());
    }

    let socket = socket_path(&user_socket_dir(), repo, ws).map_err(|why| why.to_string())?;
    if let Ok(bridge) = Bridge::connect(&socket, config()) {
        return Ok((bridge, true));
    }

    let holder = Holder::start(&socket, program, list, env).map_err(|why| why.to_string())?;
    let bridge = Bridge::connect(&socket, config()).map_err(|why| why.to_string())?;
    shell.browser.holders.insert(ws.to_owned(), holder);

    Ok((bridge, false))
}

fn launch(shell: &mut Shell, ws: &str, repo: &str, url: &str) -> Result<(Live, bool), String> {
    let profile = browser_panel::profile(&shell.launched.root, repo, ws)?;
    let class = window_class(ws).map_err(|why| why.to_string())?;
    std::fs::create_dir_all(&profile).map_err(|why| why.to_string())?;
    let list = args(&Launch {
        url,
        profile_dir: &profile,
        class: &class,
        headless: true,
        cdp: Cdp::Pipe,
    });
    let (mut bridge, joined) = connect(shell, ws, repo, list)?;
    bridge.pane().navigated(url);
    bridge.pane().shown(true);

    let live = Live {
        bridge,
        repo: repo.to_owned(),
        visible: true,
        hidden_since: None,
        started: Instant::now(),
        laid: None,
        url: url.to_owned(),
        image: None,
        decoded: None,
        decoding: false,
        copied: None,
        memory_kb: None,
        sampled: None,
        drive: Drive::default(),
        asks: comments_view::Asks::default(),
    };

    Ok((live, joined))
}

fn pump_task(cx: &Context<'_, Shell>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(PUMP).await;
            if !matches!(this.update(cx, pump), Ok(true)) {
                break;
            }
        }
    })
}

/// Whether a browser is still on screen; redraws only when what it shows changed.
fn pump(shell: &mut Shell, cx: &mut Context<'_, Shell>) -> bool {
    let shown = on_screen(shell);
    let started = shown
        .as_ref()
        .filter(|ws| shell.browser.sessions.contains_key(*ws));
    shell.browser.pages.show(started.map(String::as_str));
    let Some(ws) = shown else {
        return false;
    };
    let area = shell.browser.area.get().and_then(size_of);
    let (size, screen) = (shell.browser.size, shell.browser.screen);
    let Some(live) = shell.browser.sessions.get_mut(&ws) else {
        return true;
    };
    // while an agent drives, the banner and the steps shrink the area: scale the page, never resize it under the agent
    let held = live
        .bridge
        .drive()
        .driving
        .then(|| live.laid.map(|laid| laid.page))
        .flatten();
    let layout = area.map(|area| {
        held.map_or_else(
            || Layout::of(size, screen, area),
            |page| Layout::fitted(page, area),
        )
    });

    if let Some(layout) = layout
        && live.laid != Some(layout)
    {
        let resize = live.laid.is_none_or(|laid| laid.page != layout.page);
        live.laid = Some(layout);
        let pane = live.bridge.pane();
        pane.resized(layout.painted);
        if resize {
            pane.emulate(Some(layout.page));
        }
        cx.notify();
    }
    if let Err(why) = live.flush() {
        lose(shell, &ws, why);
        cx.notify();
        return true;
    }
    if comments_view::pump(shell, &ws) {
        cx.notify();
    }
    let Some(live) = shell.browser.sessions.get_mut(&ws) else {
        return true;
    };
    if let Some(text) = live.copied.take() {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
    if live.drive != *live.bridge.drive() {
        live.drive = live.bridge.drive().clone();
        cx.notify();
    }
    let view = live.bridge.pane().view();
    if live.url != view.address {
        live.url = view.address;
        cx.notify();
    }
    if let Some(jpeg) = view.frame
        && !live.decoding
        && live
            .decoded
            .as_ref()
            .is_none_or(|last| !Arc::ptr_eq(last, &jpeg))
    {
        live.decoded = Some(Arc::clone(&jpeg));
        live.decoding = true;
        decode(ws.clone(), jpeg, cx);
    }
    if live.sampled.is_none_or(|at| at.elapsed() >= MEMORY_EVERY) {
        live.sampled = Some(Instant::now());
        if let Some(pid) = live.bridge.pid() {
            sample(ws, pid, cx);
        }
    }

    true
}

fn size_of(bounds: Bounds<Pixels>) -> Option<Size> {
    let size = Size {
        width: browser_panel::whole(f32::from(bounds.size.width)),
        height: browser_panel::whole(f32::from(bounds.size.height)),
    };

    (size.width > 0 && size.height > 0).then_some(size)
}

/// Off the window's thread; the frame shown stays until the next is decoded, so it never flickers.
fn decode(ws: String, jpeg: Arc<[u8]>, cx: &Context<'_, Shell>) {
    let svg = cx.svg_renderer();
    let decoded = cx.background_spawn(async move {
        gpui::Image::from_bytes(ImageFormat::Jpeg, jpeg.to_vec())
            .to_image_data(svg)
            .ok()
    });

    cx.spawn(async move |this, cx| {
        let image = decoded.await;
        let _gone = this.update(cx, |shell, cx| {
            let Some(live) = shell.browser.sessions.get_mut(&ws) else {
                return;
            };
            live.decoding = false;
            let Some(image) = image else {
                return;
            };
            if let Some(old) = live.image.replace(image) {
                cx.drop_image(old, None);
            }
            cx.notify();
        });
    })
    .detach();
}

/// The browser's whole process group, never counted as the window's memory.
fn sample(ws: String, pid: u32, cx: &Context<'_, Shell>) {
    let measured = cx.background_spawn(async move { browser_panel::group_memory_kb(pid) });

    cx.spawn(async move |this, cx| {
        let kb = measured.await;
        let _gone = this.update(cx, |shell, cx| {
            let Some(live) = shell.browser.sessions.get_mut(&ws) else {
                return;
            };
            let label = |kb: Option<u64>| kb.map(browser_panel::memory_label);
            if label(live.memory_kb) != label(kb) {
                cx.notify();
            }
            live.memory_kb = kb;
        });
    })
    .detach();
}

fn show(shell: &mut Shell, side: Side, cx: &mut Context<'_, Shell>) {
    let sides = shell.diff.column.sides;
    if sides.of(side) != Content::Browser {
        shell.browser.replaced = Some(sides.of(side));
    }
    shell.diff.column.sides = sides.picked(side, Content::Browser);
    shell.diff.column.reveal(side);
    shell.save_layout(cx);
    cx.notify();
}

/// The button, the leader key and the palette: shows the side beside the agent, or gives it back.
pub(super) fn toggle(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if popout_host::raise(shell, Panel::Browser, cx) {
        return;
    }
    let Some(ws) = focused_workspace(shell) else {
        return;
    };
    if !listed(shell) {
        shell.reports.notice = Some("Open a workspace to see the browser".to_owned());
        cx.notify();
        return;
    }
    let Some(sides) = split_view::split_sides(shell) else {
        shell.reports.notice = Some("Widen the window to see the browser".to_owned());
        cx.notify();
        return;
    };
    if shell.placement(&ws) == Placement::Full {
        shell.diff.over.full = None;
        shell.diff.column.close_full(&ws);
    }
    if let Some(side) = drawn(shell, &ws) {
        let back = popout_host::in_column(shell, shell.browser.replaced);
        shell.diff.column.sides = sides.picked(side, sides.restored(back));
        shell.diff.column.reveal(side);
        shell.save_layout(cx);
        shell.focus_tab(window, cx);
    } else {
        shell.browser.auto.shown(&ws);
        shell.browser.failed.remove(&ws);
        let side = sides
            .side_of(Content::Browser)
            .unwrap_or_else(|| sides.beside_agent());
        show(shell, side, cx);
    }
    cx.notify();
}

/// Whether the workspace header's button is on; none off Fleet, which alone draws the browser.
pub(super) fn offered(shell: &Shell) -> Option<bool> {
    let ws = shell.controller.workspaces().focused()?;

    (shell.controller.screen() == Screen::Fleet).then(|| drawn(shell, ws).is_some())
}

/// Opens what the address bar holds, starting the browser for it.
fn open_address(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let Some(ws) = focused_workspace(shell) else {
        return;
    };
    let Some((field, _)) = &shell.browser.address else {
        return;
    };
    if shell.header.apps.read().is_none() {
        shell.reports.notice = Some("Apps are not read yet".to_owned());
        cx.notify();
        return;
    }
    let typed = field.read(cx).value().to_string();
    let Some(url) = normalize_url(&typed) else {
        shell.reports.notice = Some("Not an address the browser may open".to_owned());
        cx.notify();
        return;
    };
    if let Some(live) = shell.browser.sessions.get_mut(&ws) {
        live.bridge.pane().navigate(&url);
    } else if let Some(at) = target(shell, &ws) {
        shell.browser.failed.remove(&ws);
        start(shell, &ws, &at.repo, &url, true);
    } else {
        shell.reports.notice = Some("Add a repo to open a page".to_owned());
    }
    if let Some(page) = &shell.browser.page {
        window.focus(page, cx);
    }
    cx.notify();
}

fn fill_address(shell: &mut Shell, ws: &str, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if shell.browser.address.is_none() {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Address"));
        let events = cx.subscribe_in(&field, window, |shell, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                open_address(shell, window, cx);
            }
        });
        shell.browser.address = Some((field, events));
    }
    if shell.browser.page.is_none() {
        shell.browser.page = Some(cx.focus_handle());
    }
    make_size_controls(shell, window, cx);
    let Some((field, _)) = &shell.browser.address else {
        return;
    };
    let url = shell
        .browser
        .sessions
        .get(ws)
        .map_or("", |live| live.url.as_str());
    let typing = field.read(cx).focus_handle(cx).is_focused(window);

    if !typing && field.read(cx).value().as_ref() != url {
        let url = url.to_owned();
        field.update(cx, |field, cx| field.set_value(url, window, cx));
    }
}

fn size_options() -> [SharedString; 6] {
    Preset::ALL.map(|preset| SharedString::from(preset.label()))
}

fn make_size_controls(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let size = shell.browser.size;
    if shell.browser.menu.is_none() {
        let selected = Preset::ALL.iter().position(|preset| *preset == size.preset);
        let menu = Select::state(
            BROWSER_SIZE,
            &size_options(),
            selected.unwrap_or_default(),
            window,
            cx,
        );
        let events = cx.subscribe_in(&menu, window, |shell, _, event, _, cx| {
            let SelectEvent::Confirm(value) = event;
            let picked = Preset::ALL
                .into_iter()
                .find(|preset| value.as_ref().is_some_and(|value| value == preset.label()));
            if let Some(preset) = picked {
                shell.browser.size.preset = preset;
                shell.save_layout(cx);
                cx.notify();
            }
        });
        shell.browser.menu = Some((menu, events));
    }
    if shell.browser.custom.is_none() {
        let typed = browser_panel::custom_text(size.custom);
        let field = cx.new(|cx| InputState::new(window, cx).default_value(typed));
        let events = cx.subscribe_in(&field, window, |shell, field, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let typed = field.read(cx).value().to_string();
                set_custom(shell, &typed, cx);
            }
        });
        shell.browser.custom = Some((field, events));
    }
}

/// A size that is not one, or has a side past the maximum, leaves the last one in place.
fn set_custom(shell: &mut Shell, typed: &str, cx: &mut Context<'_, Shell>) {
    if let Some(size) = Emulation::parse(typed) {
        shell.browser.size.custom = size;
        shell.save_layout(cx);
    } else {
        shell.reports.notice = Some(format!("A size is WIDTHxHEIGHT, each side 1 to {MAX_SIDE}"));
    }
    cx.notify();
}

fn with_live(shell: &mut Shell, run: impl FnOnce(&mut Live)) {
    let Some(ws) = focused_workspace(shell) else {
        return;
    };
    let Some(live) = shell.browser.sessions.get_mut(&ws) else {
        return;
    };
    run(live);
    if let Err(why) = live.flush() {
        lose(shell, &ws, why);
    }
}

/// Ends a mode, since Full draws no address bar, and puts the keyboard in it.
pub(super) fn to_address(
    shell: &mut Shell,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    // the banner stands where the address bar is
    if driven(shell) {
        return false;
    }
    if !popout_host::out(shell, Panel::Browser) {
        view_mode_host::leave(shell, window, cx);
    }
    let Some((field, _)) = &shell.browser.address else {
        return false;
    };
    let focus = field.read(cx).focus_handle(cx);
    window.focus(&focus, cx);
    true
}

/// Keys the page takes while it has the keyboard; Ctrl-L goes to the address bar.
fn key(shell: &mut Shell, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let pressed: Key = key_of(&event.keystroke);
    let escape = pressed.name == "escape" && pressed.modifiers == ShellModifiers::NONE;
    if escape && driven(shell) {
        hand(shell, Hand::ToUser, cx);
        cx.stop_propagation();
        return;
    }
    if escape
        && !popout_host::out(shell, Panel::Browser)
        && view_mode_host::leave(shell, window, cx)
    {
        cx.stop_propagation();
        return;
    }
    if pressed.modifiers.contains(ShellModifiers::CTRL) && pressed.name == "l" {
        if to_address(shell, window, cx) {
            cx.stop_propagation();
        }
        return;
    }
    // the window takes the keys, for the comment being picked or written
    if shell.browser.pages.set.picking() {
        return;
    }
    let held = event.keystroke.modifiers;
    let shortcut = (held.control || held.platform) && !held.alt;
    let pasted = (shortcut && matches!(pressed.name.as_str(), "v" | "super-v"))
        .then(|| cx.read_from_clipboard().and_then(|item| item.text()))
        .flatten();
    let mut taken = false;
    with_live(shell, |live| {
        let pane = live.bridge.pane();
        if let Some(text) = &pasted {
            pane.paste(text);
            taken = true;
            return;
        }
        if shortcut && matches!(pressed.name.as_str(), "c" | "x" | "super-c" | "super-x") {
            pane.copy();
        }
        let typed = event.keystroke.key_char.as_deref();
        taken = pane.key_typing(&pressed, typed) == KeyOutcome::Consumed;
    });
    if taken {
        cx.stop_propagation();
    }
}

/// A pointer input in the window's terms.
struct Pointer {
    at: Point<Pixels>,
    kind: MouseKind,
    button: PageButton,
    held: PageButton,
    clicks: usize,
    modifiers: gpui::Modifiers,
}

fn pointer(shell: &mut Shell, input: &Pointer) {
    let Some(origin) = shell.browser.bounds.get().map(|bounds| bounds.origin) else {
        return;
    };
    let held_keys = [
        (input.modifiers.alt, Modifiers::ALT),
        (input.modifiers.control, Modifiers::CTRL),
        (input.modifiers.platform, Modifiers::META),
        (input.modifiers.shift, Modifiers::SHIFT),
    ]
    .into_iter()
    .filter(|(down, _)| *down)
    .fold(Modifiers::NONE, |all, (_, one)| all.with(one));
    let event = MouseEvent {
        kind: input.kind,
        left: browser_panel::whole(f32::from(input.at.x) - f32::from(origin.x)),
        top: browser_panel::whole(f32::from(input.at.y) - f32::from(origin.y)),
        button: input.button,
        held: input.held,
        clicks: u8::try_from(input.clicks).unwrap_or(u8::MAX),
        modifiers: held_keys,
    };

    with_live(shell, |live| live.bridge.pane().mouse(event));
}

fn release(shell: &mut Shell, event: &MouseUpEvent) {
    shell.browser.pressing = false;
    let input = Pointer {
        at: event.position,
        kind: MouseKind::Released,
        button: page_button(event.button),
        held: PageButton::None,
        clicks: event.click_count,
        modifiers: event.modifiers,
    };
    pointer(shell, &input);
}

const fn page_button(button: MouseButton) -> PageButton {
    match button {
        MouseButton::Left => PageButton::Left,
        MouseButton::Right => PageButton::Right,
        MouseButton::Middle => PageButton::Middle,
        MouseButton::Navigate(_) => PageButton::None,
    }
}

fn travel(shell: &mut Shell, control: ControlId, cx: &mut Context<'_, Shell>) {
    with_live(shell, |live| {
        let pane = live.bridge.pane();
        match control {
            BROWSER_BACK => pane.back(),
            BROWSER_FORWARD => pane.forward(),
            _ => pane.reload(),
        }
    });
    cx.notify();
}

/// Whether an agent is using the focused workspace's page.
fn driven(shell: &Shell) -> bool {
    focused_workspace(shell)
        .and_then(|ws| shell.browser.sessions.get(&ws))
        .is_some_and(|live| live.bridge.drive().driving)
}

fn icon(name: Lucide, theme: &Theme, token: Token) -> Icon {
    Icon::new(name).text_color(rgb(theme.color(token).hex()))
}

/// Who the browser goes to.
#[derive(Debug, Clone, Copy)]
enum Hand {
    /// To the user: the agents are stopped.
    ToUser,
    ToAgent,
}

fn hand(shell: &mut Shell, to: Hand, cx: &mut Context<'_, Shell>) {
    let Some(ws) = focused_workspace(shell) else {
        return;
    };
    let Some(live) = shell.browser.sessions.get_mut(&ws) else {
        return;
    };
    let sent = match to {
        Hand::ToUser => live.bridge.stop(),
        Hand::ToAgent => live.bridge.resume(),
    };
    if let Err(why) = sent {
        lose(shell, &ws, why.to_string());
    }
    cx.notify();
}

/// In the toolbar's place while an agent uses the page.
fn banner(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let live = shell.browser.sessions.get(ws);
    let address = live.map_or_default(|live| live.url.clone());
    let painted = live.and_then(|live| live.laid).map(Layout::label);
    let weak = cx.weak_entity();
    let stop = Button::new("browser-stop", "Stop", &shell.launched.theme).on_press(
        BROWSER_STOP,
        move |_, _, cx| {
            let _gone = weak.update(cx, |shell, cx| hand(shell, Hand::ToUser, cx));
        },
    );

    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S8)))
        .h(px(f32::from(size::ROW)))
        .child(icon(
            Lucide::Lock,
            &shell.launched.theme,
            Token::StatusAttention,
        ))
        .child(div().flex_none().child("Claude is using this browser"))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .typeset(text::CAPTION)
                .text_color(rgb(shell.launched.theme.color(Token::InkMuted).hex()))
                .child(address),
        )
        .children(painted.map(|painted| caption(shell, painted)))
        .child(stop)
        .into_any_element()
}

/// The steps under the page, with the way back and the setting that lets an agent in.
fn dock(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let shown = browser_panel::dock(shell.browser.sessions.get(ws)?.bridge.drive())?;
    let resume = shown.stopped.then(|| {
        let weak = cx.weak_entity();
        Button::new(
            "browser-resume",
            "Let Claude carry on",
            &shell.launched.theme,
        )
        .on_press(BROWSER_RESUME, move |_, _, cx| {
            let _gone = weak.update(cx, |shell, cx| hand(shell, Hand::ToAgent, cx));
        })
    });
    let weak = cx.weak_entity();
    let allowed = Button::new(
        "browser-allowed",
        "Allowed in config.yml",
        &shell.launched.theme,
    )
    .on_press(BROWSER_ALLOWED, move |_, window, cx| {
        let _gone = weak.update(cx, |shell, cx| open_config(shell, window, cx));
    });
    let rows = shown.steps.into_iter().map(|step| {
        let (mark, token) = match step.state {
            StepState::Done => (Lucide::Check, Token::StatusDone),
            StepState::Now => (Lucide::Loader, Token::StatusRunning),
            StepState::Stopped => (Lucide::Minus, Token::InkMuted),
        };

        div()
            .flex()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .child(icon(mark, &shell.launched.theme, token))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .typeset(text::CAPTION)
                    .child(step.what),
            )
            .child(caption(shell, step.took))
    });

    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(f32::from(space::S4)))
            .p(px(f32::from(space::S8)))
            .border_t_1()
            .border_color(rgb(shell.launched.theme.color(Token::Line).hex()))
            .child(shown.heading)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(f32::from(space::S8)))
                    .children(resume)
                    .child(allowed),
            )
            .children(rows)
            .into_any_element(),
    )
}

/// The root config, where `guard.browser-mcp` lets an agent use the browser.
fn open_config(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let Some(ws) = focused_workspace(shell) else {
        return;
    };
    let file = shell.panes.terminals.root().join("config.yml");
    shell.start_editor(&ws, (&file, None), window, cx);
}

fn toolbar(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let live = shell.browser.sessions.get(ws);
    let buttons = [
        ("browser-back", Lucide::ArrowLeft, "Back", BROWSER_BACK),
        (
            "browser-forward",
            Lucide::ArrowRight,
            "Forward",
            BROWSER_FORWARD,
        ),
        ("browser-reload", Lucide::RotateCw, "Reload", BROWSER_RELOAD),
    ]
    .map(|(id, icon, name, control)| {
        let weak = cx.weak_entity();
        IconButton::new(id, icon, name, &shell.launched.theme).on_press(control, move |_, _, cx| {
            let _gone = weak.update(cx, |shell, cx| travel(shell, control, cx));
        })
    });
    let memory = live
        .and_then(|live| live.memory_kb)
        .map(browser_panel::memory_label);

    let menu = shell
        .browser
        .menu
        .as_ref()
        .filter(|_| live.is_some())
        .map(|(state, _)| {
            Select::new(state, &size_options(), "Page size", &shell.launched.theme).short()
        });

    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .px(px(f32::from(space::S4)))
        .h(px(f32::from(size::ROW)))
        .children(buttons)
        .children(shell.browser.address.as_ref().map(|(field, _)| {
            div().flex_1().min_w_0().child(
                TextField::new(field, "Address", &shell.launched.theme)
                    .bare()
                    .code(),
            )
        }))
        .children(
            live.is_some()
                .then(|| comments_view::pick_button(shell, cx)),
        )
        .children(menu)
        .children(memory.map(|memory| caption(shell, memory)))
        .into_any_element()
}

fn caption(shell: &Shell, words: String) -> impl gpui::IntoElement {
    div()
        .flex_none()
        .typeset(text::CAPTION)
        .text_color(rgb(shell.launched.theme.color(Token::InkMuted).hex()))
        .child(words)
}

/// Under a page whose size is not the side's own: the custom field, the size and the scale.
fn footer(shell: &Shell, ws: &str) -> Option<AnyElement> {
    let laid = shell.browser.sessions.get(ws)?.laid?;
    let preset = shell.browser.size.preset;
    let custom = shell
        .browser
        .custom
        .as_ref()
        .filter(|_| preset == Preset::Custom)
        .map(|(field, _)| {
            div()
                .w(px(f32::from(size::SHORT_PICKER)))
                .flex_none()
                .child(
                    TextField::new(field, "Custom size", &shell.launched.theme)
                        .bare()
                        .code(),
                )
        });

    (preset != Preset::Fill).then(|| {
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(f32::from(space::S8)))
            .py(px(f32::from(space::S4)))
            .children(custom)
            .child(caption(shell, laid.label()))
            .into_any_element()
    })
}

fn frame(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let bounds = Rc::clone(&shell.browser.bounds);
    let live = shell.browser.sessions.get(ws);
    let image = live.and_then(|live| live.image.clone());
    let painted = live.and_then(|live| live.laid).map(|laid| laid.painted);
    let measure = canvas(move |area, _, _| bounds.set(Some(area)), |_, (), _, _| {})
        .absolute()
        .size_full();
    let mut page = div()
        .id("browser-page")
        .relative()
        .map(|page| match painted {
            Some(size) => page
                .flex_none()
                .w(px(pixels(size.width)))
                .h(px(pixels(size.height))),
            None => page.size_full(),
        })
        .overflow_hidden()
        .child(measure)
        .children(image.map(|image| {
            img(ImageSource::Render(image))
                .size_full()
                .object_fit(ObjectFit::Fill)
        }))
        .children(comments_view::overlay(shell, ws))
        .on_key_down(cx.listener(key))
        .on_scroll(cx.listener(|shell, event: &ScrollEvent, _, cx| {
            let delta = event.delta.pixel_delta(px(LINE));
            let kind = browser_panel::wheel(f32::from(delta.x), f32::from(delta.y));
            let input = Pointer {
                at: event.position,
                kind,
                button: PageButton::None,
                held: PageButton::None,
                clicks: 0,
                modifiers: event.modifiers,
            };
            pointer(shell, &input);
            cx.stop_propagation();
        }))
        .on_mouse_move(cx.listener(|shell, event: &MouseMoveEvent, _, _| {
            if shell.browser.pages.set.picking() {
                comments_view::hover(shell, event.position);
                return;
            }
            let held = event.pressed_button.map_or(PageButton::None, page_button);
            let input = Pointer {
                at: event.position,
                kind: MouseKind::Moved,
                button: held,
                held,
                clicks: 0,
                modifiers: event.modifiers,
            };
            pointer(shell, &input);
        }));

    if let Some(focus) = &shell.browser.page {
        page = page.track_focus(focus);
    }
    centred(shell, presses(page, cx).into_any_element())
}

/// The page's buttons, which pick an element instead while picking.
fn presses(mut page: Stateful<Div>, cx: &Context<'_, Shell>) -> Stateful<Div> {
    for button in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
        page = page
            .on_mouse_down(
                button,
                cx.listener(|shell, event: &MouseDownEvent, window, cx| {
                    if shell.browser.pages.set.picking() {
                        comments_view::click(shell, event.position, window, cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    shell.focus_top(false);
                    shell.focus_turns(false);
                    shell.diff.column.blur();
                    if let Some(focus) = &shell.browser.page {
                        window.focus(focus, cx);
                    }
                    let button = page_button(event.button);
                    with_live(shell, |live| live.bridge.pane().focus_changed(true));
                    shell.browser.pressing = true;
                    let input = Pointer {
                        at: event.position,
                        kind: MouseKind::Pressed,
                        button,
                        held: button,
                        clicks: event.click_count,
                        modifiers: event.modifiers,
                    };
                    pointer(shell, &input);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_up(
                button,
                cx.listener(|shell, event: &MouseUpEvent, _, _| {
                    if !shell.browser.pages.set.picking() {
                        release(shell, event);
                    }
                }),
            )
            .on_mouse_up_out(
                button,
                cx.listener(|shell, event: &MouseUpEvent, _, _| {
                    if shell.browser.pressing {
                        release(shell, event);
                    }
                }),
            );
    }

    page
}

/// The page in the middle of the side's room, which it measures to fit the next layout.
fn centred(shell: &Shell, page: AnyElement) -> AnyElement {
    let room = Rc::clone(&shell.browser.area);
    let measure = canvas(move |area, _, _| room.set(Some(area)), |_, (), _, _| {})
        .absolute()
        .size_full();

    div()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(measure)
        .child(page)
        .into_any_element()
}

/// A side of at most `MAX_SIDE` is exact as a float.
fn pixels(length: u32) -> f32 {
    f32::from(u16::try_from(length).unwrap_or(u16::MAX))
}

/// The muted line shown with no page, and the start of an app that would give one.
fn empty(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let off = target(shell, ws)
        .is_some_and(|at| browser_panel::settings(shell.header.apps.browsers(), ws, &at.repo).off);
    let failed = shell.browser.failed.contains_key(ws);
    let line = if off {
        "The browser is off for this repo"
    } else if failed {
        "The browser stopped. Reopen the side to try again"
    } else {
        "No page. Start the dev server or type an address"
    };
    let start = (!off)
        .then(|| {
            shell
                .header
                .apps
                .menu(ws)
                .rows
                .into_iter()
                .find(|row| row.toggle == Toggle::Start && !row.blocked)
        })
        .flatten()
        .map(|row| {
            let weak = cx.weak_entity();
            Button::new(
                "browser-start",
                format!("Start {}", row.label),
                &shell.launched.theme,
            )
            .on_press(BROWSER_START, move |_, _, cx| {
                let _gone = weak.update(cx, |shell, cx| header_host::press_app(shell, &row, cx));
            })
        });

    div()
        .p(px(PAD))
        .flex()
        .flex_col()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .text_color(rgb(shell.launched.theme.color(Token::InkMuted).hex()))
        .child(line)
        .children(start)
        .into_any_element()
}

/// The page's address, once there is one.
pub(super) fn address(shell: &Shell, ws: &str) -> Option<String> {
    shell.browser.sessions.get(ws).map(|live| live.url.clone())
}

/// Whether the page takes the keys typed, for the side's frame.
pub(super) const fn has_keyboard(shell: &Shell) -> bool {
    shell.browser.keyboard
}

pub(super) fn area(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let body = if shell.browser.sessions.contains_key(ws) {
        frame(shell, ws, cx)
    } else {
        empty(shell, ws, cx)
    };
    let driving = shell
        .browser
        .sessions
        .get(ws)
        .is_some_and(|live| live.bridge.drive().driving);
    // Full draws no toolbar, but who has the page must always show
    let full = !popout_host::out(shell, Panel::Browser) && view_mode_host::full(shell).is_some();
    let head = match (driving, full) {
        (true, _) => Some(banner(shell, ws, cx)),
        (false, false) => Some(toolbar(shell, ws, cx)),
        (false, true) => None,
    };

    div()
        .size_full()
        .flex()
        .flex_col()
        .when(driving, |side| {
            side.border_2().border_color(rgb(shell
                .launched
                .theme
                .color(Token::StatusAttention)
                .hex()))
        })
        .children(head)
        .child(body)
        .children(footer(shell, ws))
        .children(dock(shell, ws, cx))
        .children(
            shell
                .browser
                .sessions
                .contains_key(ws)
                .then(|| comments_view::panel(shell, ws, cx))
                .flatten(),
        )
        .into_any_element()
}
