//! The full-screen ticket reader: its reads, keys and drawing.

use std::time::Duration;

use gpui::{
    AnyElement, Context, ImageSource, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    ParentElement as _, Resource, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, point, px, rgb,
};
use gpui_component::text::{MarkdownExtensions, TextView};
use ob_gui_api::control_ids::{
    TICKET_BACK, TICKET_BROWSER, TICKET_CLOSE, TICKET_LINK, TICKET_RETRY,
};
use ob_gui_api::metrics::space;
use ob_gui_api::{Key, Modifiers, Token};
use ob_gui_views::{Fetch as _, TicketRead, TicketReader, TicketRef};
use ob_proto::gui::TicketDoc;

use super::{Cover, Overlay, Shell};
use crate::chords::{CHORDS, is_full_diff};
use crate::click_log::Press as _;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::daemon::Daemon;
use crate::tabs::Tab;
use crate::{full_diff, lines_view, screens, status_bar};

const FACTS_WIDTH: f32 = 280.0;
const STEP: f32 = 60.0;
/// A tracker's own program runs twice for one ticket, and the server gives each run a minute.
const READ_LIMIT: Duration = Duration::from_secs(130);

/// The open reader and where its main column is scrolled to.
#[derive(Default)]
pub(super) struct TicketHost {
    pub(super) open: Option<TicketReader>,
    scroll: ScrollHandle,
    /// Where the side column is scrolled to, which follows the picked link.
    details: ScrollHandle,
    /// The link the keys have picked, counted among the side column's links.
    picked: Option<usize>,
    /// The number of the last read asked for, never reused, so a late reply names no later one.
    reads: u64,
}

impl TicketHost {
    const fn next_read(&mut self) -> u64 {
        self.reads = self.reads.saturating_add(1);
        self.reads
    }
}

pub(super) fn open(
    shell: &mut Shell,
    reader: TicketReader,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    // the reader's keys reach the window only while it holds the focus
    window.focus(&shell.window.focus, cx);
    let number = shell.work.ticket.next_read();
    shell.work.ticket.open = Some(reader.again(number));
    read(shell, false, cx);
}

/// A screen or window chord leaves the reader, as it leaves the full diff.
pub(super) fn leave(shell: &mut Shell, event: &KeyDownEvent) {
    if !is_full_diff(event)
        && (screens::of_key(&event.keystroke).is_some()
            || CHORDS.iter().any(|chord| (chord.matches)(event)))
    {
        shell.work.ticket.open = None;
    }
}

fn load(daemon: Option<&Daemon>, path: &str) -> Result<TicketDoc, String> {
    let daemon = daemon.ok_or("No server: cannot read the ticket")?;
    let body = daemon.get(path).map_err(|error| error.to_string())?;
    serde_json::from_str(&body).map_err(|error| error.to_string())
}

/// Read the shown ticket from its start; `fresh` skips the server's cache.
fn read(shell: &mut Shell, fresh: bool, cx: &Context<'_, Shell>) {
    let Some((target, awaiting)) = shell
        .work
        .ticket
        .open
        .as_ref()
        .and_then(|reader| Some((reader.target()?.clone(), reader.awaiting())))
    else {
        return;
    };
    shell.work.ticket.picked = None;
    shell.work.ticket.scroll.set_offset(point(px(0.0), px(0.0)));
    shell
        .work
        .ticket
        .details
        .set_offset(point(px(0.0), px(0.0)));
    let daemon = shell
        .reach
        .daemon
        .clone()
        .filter(|_| !shell.link.down())
        .map(|daemon| daemon.within(READ_LIMIT));
    let path = if fresh {
        format!("{}&fresh=1", target.path())
    } else {
        target.path()
    };
    cx.spawn(async move |this, cx| {
        let reply = cx
            .background_executor()
            .spawn(async move { load(daemon.as_ref(), &path) })
            .await;
        this.update(cx, |shell, cx| {
            answered(shell, awaiting, reply);
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

fn answered(shell: &mut Shell, awaiting: u64, reply: Result<TicketDoc, String>) {
    shell.work.ticket.open = shell
        .work
        .ticket
        .open
        .take()
        .map(|reader| reader.answered(awaiting, reply));
}

/// What the side column's links open, in the order drawn.
fn links(shell: &Shell) -> Vec<TicketRef> {
    shell
        .work
        .ticket
        .open
        .as_ref()
        .map_or_else(Vec::new, |reader| {
            reader
                .facts()
                .into_iter()
                .filter_map(|line| line.open)
                .collect()
        })
}

/// Move the picked link on by one, or back, wrapping round.
fn pick(shell: &mut Shell, forward: bool) {
    let count = links(shell).len();
    let last = count.saturating_sub(1);
    shell.work.ticket.picked = (count > 0).then(|| match (shell.work.ticket.picked, forward) {
        (None, true) => 0,
        (None, false) => last,
        (Some(at), true) => Some(at.saturating_add(1))
            .filter(|&next| next < count)
            .unwrap_or_default(),
        (Some(at), false) => at.checked_sub(1).unwrap_or(last),
    });
    reveal_picked(&shell.work.ticket);
}

fn reveal_picked(host: &TicketHost) {
    let (Some(at), Some(reader)) = (host.picked, host.open.as_ref()) else {
        return;
    };
    let line = reader
        .facts()
        .iter()
        .enumerate()
        .filter(|(_, line)| line.open.is_some())
        .nth(at)
        .map(|(index, _)| index);
    if let Some(line) = line {
        host.details.scroll_to_item(line);
    }
}

pub(super) fn follow(shell: &mut Shell, target: TicketRef, cx: &Context<'_, Shell>) {
    let number = shell.work.ticket.next_read();
    shell.work.ticket.open = shell
        .work
        .ticket
        .open
        .take()
        .map(|reader| reader.follow(target, number));
    read(shell, false, cx);
}

fn back(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let number = shell.work.ticket.next_read();
    shell.work.ticket.open = shell
        .work
        .ticket
        .open
        .take()
        .and_then(|reader| reader.back(number));
    read(shell, false, cx);
}

fn retry(shell: &mut Shell, cx: &Context<'_, Shell>) {
    // a held key would pile reads behind the one in flight, which is the one waited for
    let reading = shell.work.ticket.open.as_ref().map(TicketReader::read);
    if matches!(reading, Some(TicketRead::Loading)) {
        return;
    }
    let number = shell.work.ticket.next_read();
    shell.work.ticket.open = shell
        .work
        .ticket
        .open
        .take()
        .map(|reader| reader.again(number));
    read(shell, true, cx);
}

/// The shown ticket's web page.
fn page(shell: &Shell) -> Option<String> {
    match shell.work.ticket.open.as_ref()?.read() {
        TicketRead::Shown(doc) => {
            Some(doc.url.clone()).filter(|url| crate::thread::message::web(url))
        }
        TicketRead::Loading | TicketRead::Failed(_) => None,
    }
}

pub(super) fn shown(shell: &Shell) -> bool {
    shell.layers.cover == Cover::None
        && shell.full_diff().is_none()
        && shell.layers.overlay == Overlay::Tab(Tab::Work)
        && shell.work.ticket.open.is_some()
}

fn scroll_by(shell: &Shell, by: f32) {
    let offset = shell.work.ticket.scroll.offset();
    let lowest = -f32::from(shell.work.ticket.scroll.max_offset().y);
    let top = (f32::from(offset.y) - by).max(lowest).min(0.0);
    shell
        .work
        .ticket
        .scroll
        .set_offset(point(offset.x, px(top)));
}

/// What a key does in the reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    Close,
    Back,
    Again,
    Browser,
    Down,
    Up,
    Page,
    NextLink,
    PreviousLink,
    Follow,
}

pub(crate) fn command(key: &Key) -> Option<Command> {
    Some(match key.name.as_str() {
        _ if key.modifiers != Modifiers::NONE => return None,
        "escape" | "q" => Command::Close,
        "backspace" => Command::Back,
        "r" => Command::Again,
        "o" => Command::Browser,
        "j" | "down" => Command::Down,
        "k" | "up" => Command::Up,
        "space" => Command::Page,
        "n" => Command::NextLink,
        "p" => Command::PreviousLink,
        "enter" => Command::Follow,
        _ => return None,
    })
}

/// While the reader is shown it takes every unchorded key, so none reaches the list under it.
pub(super) fn key(shell: &mut Shell, key: &Key, cx: &mut Context<'_, Shell>) -> bool {
    let chorded = [Modifiers::CTRL, Modifiers::ALT, Modifiers::SUPER];
    if !shown(shell) || chorded.iter().any(|&held| key.modifiers.contains(held)) {
        return false;
    }
    match command(key) {
        Some(Command::Close) => shell.work.ticket.open = None,
        Some(Command::Back) => back(shell, cx),
        Some(Command::Again) => retry(shell, cx),
        Some(Command::Browser) => {
            if let Some(url) = page(shell) {
                cx.open_url(&url);
            }
        }
        Some(Command::Down) => scroll_by(shell, STEP),
        Some(Command::Up) => scroll_by(shell, -STEP),
        Some(Command::Page) => scroll_by(shell, STEP * 6.0),
        Some(Command::NextLink) => pick(shell, true),
        Some(Command::PreviousLink) => pick(shell, false),
        Some(Command::Follow) => {
            let picked = shell.work.ticket.picked;
            if let Some(target) = picked.and_then(|at| links(shell).into_iter().nth(at)) {
                follow(shell, target, cx);
            }
        }
        None => {}
    }
    cx.notify();

    true
}

/// Tracker markdown is untrusted: no raw HTML is parsed, no image is fetched and only web links open.
fn markdown(id: String, body: String) -> AnyElement {
    TextView::markdown(SharedString::from(id), body)
        .selectable(true)
        .markdown_extensions(MarkdownExtensions::default().raw_html(false))
        // an asset that does not exist, so nothing is read from the image's address
        .image_source(|_| ImageSource::Resource(Resource::Embedded(SharedString::default())))
        .on_link_click(|url, _, _, cx| {
            if crate::thread::message::web(url) {
                cx.open_url(url);
            }
        })
        .into_any_element()
}

fn header(shell: &Shell, reader: &TicketReader, cx: &Context<'_, Shell>) -> gpui::Div {
    let title = reader.title();
    let button =
        |id: &'static str, label: &'static str| Button::new(id, label, &shell.launched.theme);
    let (backing, browsing, closing) = (
        cx.entity().downgrade(),
        cx.entity().downgrade(),
        cx.entity().downgrade(),
    );

    div()
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S8)))
        .py(px(f32::from(space::S4)))
        .border_b_1()
        .border_color(rgb(shell.launched.theme.color(Token::Line).hex()))
        .child(
            button("ticket-back", "Go back").on_press(TICKET_BACK, move |_, window, cx| {
                let _gone = backing.update(cx, |shell, cx| {
                    window.focus(&shell.window.focus, cx);
                    back(shell, cx);
                    cx.notify();
                });
            }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgb(shell.launched.theme.color(Token::InkBright).hex()))
                .child(title),
        )
        .child(
            button("ticket-browser", "Open in browser")
                .disabled(page(shell).is_none())
                .on_press(TICKET_BROWSER, move |_, window, cx| {
                    let url = browsing
                        .update(cx, |shell, cx| {
                            window.focus(&shell.window.focus, cx);
                            page(shell)
                        })
                        .ok()
                        .flatten();
                    if let Some(url) = url {
                        cx.open_url(&url);
                    }
                }),
        )
        .child(
            button("ticket-close", "Close").on_press(TICKET_CLOSE, move |_, window, cx| {
                let _gone = closing.update(cx, |shell, cx| {
                    window.focus(&shell.window.focus, cx);
                    shell.work.ticket.open = None;
                    cx.notify();
                });
            }),
        )
}

fn facts(shell: &Shell, reader: &TicketReader, cx: &Context<'_, Shell>) -> AnyElement {
    let mut linked = 0..;
    let lines = reader.facts().into_iter().enumerate().map(|(index, line)| {
        let picked = line.open.is_some() && linked.next() == shell.work.ticket.picked;
        let text = if picked {
            format!("› {}", line.span.text)
        } else {
            line.span.text
        };
        let row = div()
            .flex_none()
            .text_color(rgb(shell.launched.theme.color(line.span.token).hex()))
            .child(text);
        let Some(target) = line.open else {
            return row.into_any_element();
        };
        let pressed = cx.entity().downgrade();

        row.id(("ticket-link", index))
            .clickable(&shell.launched.theme)
            .on_press(TICKET_LINK, move |_, window, cx| {
                let _gone = pressed.update(cx, |shell, cx| {
                    window.focus(&shell.window.focus, cx);
                    follow(shell, target.clone(), cx);
                    cx.notify();
                });
            })
            .into_any_element()
    });

    div()
        .id("ticket-facts")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&shell.work.ticket.details)
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S4)))
        .p(px(f32::from(space::S8)))
        .children(lines)
        .into_any_element()
}

fn body(shell: &Shell, reader: &TicketReader, cx: &Context<'_, Shell>) -> AnyElement {
    let muted = rgb(shell.launched.theme.color(Token::InkMuted).hex());
    let column = div()
        .id("ticket-body")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&shell.work.ticket.scroll)
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)));
    match reader.read() {
        TicketRead::Loading => column.text_color(muted).child("Loading ticket…"),
        TicketRead::Failed(why) => {
            lines_view::fault(why);
            let retrying = cx.entity().downgrade();
            column
                .child(
                    div()
                        .text_color(muted)
                        .child("The ticket could not be read."),
                )
                .child(div().flex().child(
                    Button::new("ticket-retry", "Try again", &shell.launched.theme).on_press(
                        TICKET_RETRY,
                        move |_, window, cx| {
                            let _gone = retrying.update(cx, |shell, cx| {
                                window.focus(&shell.window.focus, cx);
                                retry(shell, cx);
                                cx.notify();
                            });
                        },
                    ),
                ))
        }
        TicketRead::Shown(_) => {
            let target = reader.target().map_or_default(TicketRef::path);
            let now = i64::try_from(status_bar::epoch_ms()).unwrap_or_default();
            column.children(
                reader
                    .body(now)
                    .into_iter()
                    .enumerate()
                    .map(|(index, block)| {
                        div()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .children(block.head.map(|head| div().text_color(muted).child(head)))
                            .children(
                                (!block.markdown.is_empty())
                                    .then(|| markdown(format!("{target}-{index}"), block.markdown)),
                            )
                    }),
            )
        }
    }
    .into_any_element()
}

/// The reader over the whole body, while it is open on the Work screen.
pub(super) fn area(shell: &Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let reader = shell.work.ticket.open.as_ref().filter(|_| shown(shell))?;

    Some(full_diff::frame(
        &shell.launched.theme,
        header(shell, reader, cx),
        full_diff::Column {
            width: FACTS_WIDTH,
            count: "Details".to_owned(),
            files: facts(shell, reader, cx),
        },
        body(shell, reader, cx),
    ))
}
