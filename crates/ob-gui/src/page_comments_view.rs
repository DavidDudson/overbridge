//! Picking an element of the page beside the agent: the questions asked of the page, the highlight, pins, list and send.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Pixels, Point, Styled as _, Window,
    div, px, rgb,
};
use gpui_component::input::InputState;
use ob_browser::{Answer, Area, Element, Query};
use ob_gui_api::control_ids::{BROWSER_COMMENT, BROWSER_PICK, BROWSER_SEND};
use ob_gui_api::metrics::{radius, space};
use ob_gui_api::{Key, Size, Token};

use super::super::Shell;
use super::super::artifacts_host::comments_view::{beside_agent, take_keys, writing};
use super::{Live, Panel, drawn, focused_workspace, listed, lose, popout_host};
use crate::browser_panel;
use crate::click_log::Press as _;
use crate::comment_dock::{self, pin};
use crate::comment_set::Pressed;
use crate::controls::button::Button;

/// The least time between two reads of the commented elements.
const PROBE_EVERY: Duration = Duration::from_millis(250);

/// The questions one browser has yet to answer.
#[derive(Default)]
pub(super) struct Asks {
    /// The token of the hover question in flight, and the point to ask about after it.
    hovering: Option<u64>,
    next: Option<(u32, u32)>,
    clicked: Option<u64>,
    probing: Option<u64>,
    probed_at: Option<Instant>,
    /// The page painted since its elements were last read.
    pub(super) painted: bool,
    pub(super) answers: Vec<(u64, Answer)>,
    pub(super) hover: Option<Element>,
}

/// The workspace whose page takes comment keys.
pub(in super::super) fn live(shell: &Shell) -> Option<String> {
    let ws = focused_workspace(shell)?;

    (listed(shell)
        && beside_agent(shell)
        && drawn(shell, &ws).is_some()
        && shell.browser.sessions.contains_key(&ws))
    .then_some(ws)
}

/// The same workspace in the browser's own window, which nothing in the main window covers.
fn popped(shell: &Shell) -> Option<String> {
    focused_workspace(shell).filter(|ws| {
        popout_host::out(shell, Panel::Browser) && shell.browser.sessions.contains_key(ws)
    })
}

/// Whether the page takes comment keys before the artifacts: a comment being written on it, or picking with none being written on them.
pub(in super::super) fn engaged(shell: &Shell) -> bool {
    let comments = &shell.browser.pages.set;

    live(shell)
        .is_some_and(|ws| comments.draft(&ws).is_some() || comments.picking() && !writing(shell))
}

/// Takes the comment keys: every unchorded one while a comment is written.
pub(in super::super) fn key(
    shell: &mut Shell,
    key: &Key,
    typed: Option<&str>,
    window: &Window,
    cx: &Context<'_, Shell>,
) -> bool {
    let ws = live(shell);
    press(shell, ws, (key, typed), window, cx)
}

/// The same keys in the browser's own window.
pub(in super::super) fn popped_key(
    shell: &mut Shell,
    key: &Key,
    typed: Option<&str>,
    window: &Window,
    cx: &Context<'_, Shell>,
) -> bool {
    let ws = popped(shell);
    press(shell, ws, (key, typed), window, cx)
}

fn press(
    shell: &mut Shell,
    ws: Option<String>,
    (key, typed): (&Key, Option<&str>),
    window: &Window,
    cx: &Context<'_, Shell>,
) -> bool {
    let Some(ws) = ws else {
        return false;
    };
    let in_address = shell.browser.address.as_ref().is_some_and(|(field, _)| {
        use gpui::Focusable as _;

        field.read_with(cx, |field: &InputState, cx| {
            field.focus_handle(cx).is_focused(window)
        })
    });
    if in_address {
        return false;
    }
    match shell.browser.pages.set.key(&ws, key, typed) {
        Pressed::Ignored => false,
        Pressed::Changed => {
            clear_hover(shell, &ws);
            true
        }
        Pressed::Send => {
            send(shell, &ws, cx);
            true
        }
    }
}

fn clear_hover(shell: &mut Shell, ws: &str) {
    if !shell.browser.pages.set.picking()
        && let Some(live) = shell.browser.sessions.get_mut(ws)
    {
        live.asks.hover = None;
        live.asks.next = None;
    }
}

/// Where on the page a pointer at `at` is.
fn page_point(shell: &mut Shell, at: Point<Pixels>) -> Option<(String, u32, u32)> {
    let origin = shell.browser.bounds.get()?.origin;
    let ws = focused_workspace(shell)?;
    let left = browser_panel::whole(f32::from(at.x) - f32::from(origin.x));
    let top = browser_panel::whole(f32::from(at.y) - f32::from(origin.y));
    let live = shell.browser.sessions.get_mut(&ws)?;
    let (left, top) = live.bridge.pane().page_point(left, top)?;

    Some((ws, left, top))
}

fn ask(shell: &mut Shell, ws: &str, run: impl FnOnce(&mut Live)) {
    let Some(live) = shell.browser.sessions.get_mut(ws) else {
        return;
    };
    run(live);
    if let Err(why) = live.flush() {
        lose(shell, ws, why);
    }
}

pub(super) fn click(
    shell: &mut Shell,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    take_keys(shell, window, cx);
    if let Some((ws, left, top)) = page_point(shell, at) {
        ask(shell, &ws, |live| {
            let page = live.url.clone();
            live.asks.clicked = Some(live.bridge.ask(Query::At { page, left, top }));
        });
    }
}

/// One question at a time: a fast pointer asks only about where it ends up.
pub(super) fn hover(shell: &mut Shell, at: Point<Pixels>) {
    if let Some((ws, left, top)) = page_point(shell, at) {
        ask(shell, &ws, |live| {
            if live.asks.hovering.is_some() {
                live.asks.next = Some((left, top));
            } else {
                let page = live.url.clone();
                live.asks.hovering = Some(live.bridge.ask(Query::At { page, left, top }));
            }
        });
    }
}

/// The size the page is laid out at, which the side may paint smaller.
fn page_size(live: &Live) -> Option<Size> {
    live.laid.map(|laid| Size {
        width: laid.page.width,
        height: laid.page.height,
    })
}

/// Takes what the page answered and reads the commented elements again after it painted; whether to redraw.
pub(super) fn pump(shell: &mut Shell, ws: &str) -> bool {
    let picking = shell.browser.pages.set.picking();
    let Some(live) = shell.browser.sessions.get_mut(ws) else {
        return false;
    };
    let Some(size) = page_size(live) else {
        return false;
    };
    let address = live.url.clone();
    let mut redraw = false;

    for (token, answer) in std::mem::take(&mut live.asks.answers) {
        match answer {
            Answer::At(element) if live.asks.clicked == Some(token) => {
                live.asks.clicked = None;
                if let Some(element) = element {
                    shell.artifacts.comments.keep();
                    shell.browser.pages.open(ws, &address, size, element);
                    redraw = true;
                }
            }
            Answer::At(element) if live.asks.hovering == Some(token) => {
                live.asks.hovering = None;
                let element = element.filter(|_| picking);
                redraw |= live.asks.hover != element;
                live.asks.hover = element;
                if let Some((left, top)) = live.asks.next.take() {
                    let page = address.clone();
                    live.asks.hovering = Some(live.bridge.ask(Query::At { page, left, top }));
                }
            }
            Answer::Probe(found) if live.asks.probing == Some(token) => {
                live.asks.probing = None;
                redraw |= shell.browser.pages.probed(ws, &address, size.width, &found);
            }
            Answer::At(_) | Answer::Probe(_) => {}
        }
    }

    let due = live.asks.painted
        && live.asks.probing.is_none()
        && live
            .asks
            .probed_at
            .is_none_or(|at| at.elapsed() >= PROBE_EVERY);
    if due {
        let targets = shell.browser.pages.targets(ws, &address);
        live.asks.painted = false;
        if !targets.is_empty() {
            live.asks.probed_at = Some(Instant::now());
            live.asks.probing = Some(live.bridge.ask(Query::Probe {
                page: address,
                list: targets,
            }));
        }
    }

    redraw
}

fn send(shell: &mut Shell, ws: &str, cx: &Context<'_, Shell>) {
    let Some(message) = shell.browser.pages.send(ws) else {
        return;
    };
    let ws = ws.to_owned();
    let pending = match shell.diff.diffs.prepare_send(&ws, &message) {
        Ok(pending) => pending,
        Err(why) => return sent(shell, &ws, Err(why)),
    };
    cx.spawn(async move |this, cx| {
        let reply = cx
            .background_executor()
            .spawn(async move { pending.send() })
            .await;
        this.update(cx, |shell, cx| {
            sent(shell, &ws, reply);
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

fn sent(shell: &mut Shell, ws: &str, reply: Result<(), String>) {
    shell.browser.pages.set.settle(reply.is_ok());
    if let Err(why) = reply {
        shell.report(format!("{ws}: comments not sent: {why}"));
    }
}

/// The toolbar's switch for picking an element.
pub(super) fn pick_button(shell: &Shell, cx: &Context<'_, Shell>) -> Button {
    let weak = cx.weak_entity();
    let picking = shell.browser.pages.set.picking();
    let label = if picking { "Done picking" } else { "Comment" };

    Button::new("browser-pick", label.to_owned(), &shell.launched.theme)
        .in_bar()
        .on_press(BROWSER_PICK, move |_, window, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                take_keys(shell, window, cx);
                shell.browser.pages.set.toggle_picking();
                if let Some(ws) = focused_workspace(shell) {
                    clear_hover(shell, &ws);
                }
                cx.notify();
            });
        })
}

/// The hovered element's outline and each comment's pin, over the page's picture.
pub(super) fn overlay(shell: &Shell, ws: &str) -> Vec<AnyElement> {
    let Some(live) = shell.browser.sessions.get(ws) else {
        return Vec::new();
    };
    let (Some(size), Some(bounds)) = (page_size(live), shell.browser.bounds.get()) else {
        return Vec::new();
    };
    // the picture is stretched to the side, so the page's pixels are too
    let scale = |value: i32, shown: Pixels, page: u32| {
        let value = value.clamp(i16::MIN.into(), i16::MAX.into());
        let value = f32::from(i16::try_from(value).unwrap_or_default());
        let page = f32::from(u16::try_from(page.max(1)).unwrap_or(u16::MAX));

        px(value * f32::from(shown) / page)
    };
    let place = |area: Area| {
        (
            scale(area.left, bounds.size.width, size.width),
            scale(area.top, bounds.size.height, size.height),
            scale(area.width, bounds.size.width, size.width),
            scale(area.height, bounds.size.height, size.height),
        )
    };
    let outline = live.asks.hover.as_ref().map(|element| {
        let (left, top, width, height) = place(element.area);

        div()
            .absolute()
            .left(left)
            .top(top)
            .w(width)
            .h(height)
            .border_2()
            .rounded(px(f32::from(radius::POPUP)))
            .border_color(rgb(shell.launched.theme.color(Token::Primary).hex()))
            .into_any_element()
    });
    let pins = shell
        .browser
        .pages
        .pins(ws, &live.url)
        .into_iter()
        .map(|(number, area)| {
            let (left, top, ..) = place(area);

            div()
                .absolute()
                .left(left.max(px(0.0)))
                .top(px((f32::from(top) - f32::from(space::S8)).max(0.0)))
                .child(pin(&shell.launched.theme, number))
                .into_any_element()
        });

    outline.into_iter().chain(pins).collect()
}

/// The comments for the agent, under the page. None when there is nothing to say.
pub(super) fn panel(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let comments = &shell.browser.pages.set;
    let key = ws.to_owned();
    let (held, writing) = (comments.of(&key), comments.draft(&key));
    if !comments.picking() && held.is_empty() {
        return None;
    }
    let hint = (comments.picking() && writing.is_none()).then_some("Click something on the page.");
    let unsent = comments.unsent(&key);
    let send_button = (unsent > 0).then(|| {
        let weak = cx.weak_entity();
        let ws = key.clone();
        Button::new(
            "browser-send",
            format!("Send {unsent}"),
            &shell.launched.theme,
        )
        .disabled(comments.sending())
        .on_press(BROWSER_SEND, move |_, _, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                send(shell, &ws, cx);
                cx.notify();
            });
        })
    });
    let rows = (1_usize..)
        .zip(held)
        .map(|(number, item)| {
            let weak = cx.weak_entity();
            let ws = key.clone();
            let row = comment_dock::Entry {
                number,
                target: Some(shell.browser.pages.selector(&item.anchor).to_owned()),
                body: item.body.clone(),
                state: item.state.label(),
            };

            comment_dock::entry(&shell.launched.theme, "browser", row)
                .on_press(BROWSER_COMMENT, move |_, window, cx| {
                    let _gone = weak.update(cx, |shell, cx| {
                        take_keys(shell, window, cx);
                        shell
                            .browser
                            .pages
                            .set
                            .reopen(&ws, number.saturating_sub(1));
                        cx.notify();
                    });
                })
                .into_any_element()
        })
        .collect();

    Some(comment_dock::dock(
        &shell.launched.theme,
        comment_dock::Dock {
            prefix: "browser",
            hint,
            send: send_button,
            rows,
            draft: writing.map(|writing| {
                let selector = shell.browser.pages.selector(&writing.anchor).to_owned();
                (selector, writing.body.clone())
            }),
        },
    ))
}
