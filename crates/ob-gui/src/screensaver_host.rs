//! When the screensaver shows. While it does the shell draws nothing else, no terminal sends frames, and the first
//! key, press, pointer move or scroll wakes the window and goes no further.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, AppContext as _, Context, DispatchPhase, Entity, InteractiveElement as _,
    IntoElement, MouseDownEvent, MouseEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    ScrollEvent, Styled as _, Subscription, Task, WeakEntity, Window, canvas, deferred, div,
};
use ob_gui_api::LimitWindow;
use ob_gui_screensaver::ScreensaverSection;
use ob_gui_screensaver::fleet::{Views, fleet};
use ob_gui_screensaver_gpui::Screensaver;
use ob_gui_views::ViewKey;
use ob_proto::gui::check_queue::CheckQueue;
use ob_proto::gui::perf::Procs;
use ob_proto::gui::{Armadas, Departures, Sidebar};

use super::Shell;
use crate::status_bar;
use crate::worker::{self, Event, Settings};

/// What a stub window's scene is made from, so a capture of it is the same every time.
const STUB_SEED: u64 = 2845;

/// What the fleet is made from.
const VIEWS: [ViewKey; 5] = [
    ViewKey::Sidebar,
    ViewKey::Armadas,
    ViewKey::Procs,
    ViewKey::Checks,
    ViewKey::Departures,
];

/// Shared with the input listeners, which run outside the shell.
#[derive(Default)]
struct Gate {
    open: Cell<bool>,
    last_input: Cell<Option<Instant>>,
    /// The press that woke the window still has its release to come.
    swallow_release: Cell<bool>,
}

#[derive(Default)]
struct Feed {
    /// The views asked for that have not answered. The fleet waits for them, so none lands as a change.
    waiting: Vec<ViewKey>,
    /// Whether a fleet has been made.
    synced: bool,
    sidebar: Option<Sidebar>,
    armadas: Option<Armadas>,
    procs: Option<Procs>,
    queue: Option<CheckQueue>,
    departures: Option<Departures>,
}

impl Feed {
    fn expect(&mut self, key: ViewKey) {
        if !self.waiting.contains(&key) {
            self.waiting.push(key);
        }
    }

    /// Take one of `VIEWS`' answers, no body for a failed read. True when the fleet can be made.
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "only what `VIEWS` lists is made into the fleet"
    )]
    fn answer(&mut self, key: &ViewKey, body: Option<&str>) -> bool {
        fn read<T: serde::de::DeserializeOwned>(body: Option<&str>, into: &mut Option<T>) {
            if let Some(view) = body.and_then(|text| serde_json::from_str(text).ok()) {
                *into = Some(view);
            }
        }
        match key {
            ViewKey::Sidebar => read(body, &mut self.sidebar),
            ViewKey::Armadas => read(body, &mut self.armadas),
            ViewKey::Procs => read(body, &mut self.procs),
            ViewKey::Checks => read(body, &mut self.queue),
            ViewKey::Departures => read(body, &mut self.departures),
            _ => return false,
        }
        self.waiting.retain(|asked| asked != key);

        self.waiting.is_empty()
    }
}

struct Showing {
    view: Entity<Screensaver>,
    feed: Feed,
}

pub(super) struct ScreensaverHost {
    gate: Rc<Gate>,
    showing: Option<Showing>,
    pub(super) idle_after: Option<Duration>,
    section: ScreensaverSection,
    /// The one wait for the idle time, re-armed when input came during it.
    idle: Option<Task<()>>,
    _keys: Subscription,
}

impl ScreensaverHost {
    pub(super) fn new(settings: &Settings, window: &Window, cx: &mut Context<'_, Shell>) -> Self {
        let gate = Rc::new(Gate::default());
        let (heard, shell, own) = (Rc::clone(&gate), cx.weak_entity(), window.window_handle());
        let keys = cx.intercept_keystrokes(move |_, window, cx| {
            if window.window_handle() != own {
                return;
            }
            heard.last_input.set(Some(cx.background_executor().now()));
            if heard.open.get() {
                cx.stop_propagation();
                wake(&shell, window, cx);
            }
        });
        let section = settings
            .sock
            .as_deref()
            .map_or_else(ScreensaverSection::default, worker::load_screensaver);
        let idle_after = section.idle_after();
        let idle = idle_after.map(|after| wait(Rc::clone(&gate), after, window, cx));
        Self {
            gate,
            showing: None,
            idle_after,
            section,
            idle,
            _keys: keys,
        }
    }

    pub(super) const fn is_open(&self) -> bool {
        self.showing.is_some()
    }
}

pub(super) fn open(shell: &mut Shell, window: &Window, cx: &mut Context<'_, Shell>) {
    if shell.screensaver.is_open() {
        return;
    }
    let software = window
        .gpu_specs()
        .is_some_and(|gpu| gpu.is_software_emulated);
    let still = software || cx.reduce_motion();
    let seed = shell
        .reach
        .stub
        .as_ref()
        .map_or_else(status_bar::epoch_ms, |_| STUB_SEED);
    let labels = shell.screensaver.section.labels;
    let view = cx.new(|cx| Screensaver::new(seed, window, still, cx).with_labels(labels));
    shell.screensaver.showing = Some(Showing {
        view,
        feed: Feed {
            waiting: VIEWS.to_vec(),
            ..Feed::default()
        },
    });
    shell.screensaver.gate.open.set(true);
    for key in VIEWS {
        shell.read_view(key, cx);
    }
    cx.notify();
}

pub(super) fn close(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let Some(showing) = shell.screensaver.showing.take() else {
        return;
    };
    showing.view.update(cx, |view, _| view.release(window));
    shell.screensaver.gate.open.set(false);
    arm(shell, window, cx);
    cx.notify();
}

fn wake(shell: &WeakEntity<Shell>, window: &mut Window, cx: &mut App) {
    // fails only once the window is gone
    drop(shell.update(cx, |shell, cx| close(shell, window, cx)));
}

/// Start the wait for the idle time again, when one is set.
pub(super) fn arm(shell: &mut Shell, window: &Window, cx: &Context<'_, Shell>) {
    let host = &mut shell.screensaver;
    host.idle = host
        .idle_after
        .map(|after| wait(Rc::clone(&host.gate), after, window, cx));
}

/// Open the screensaver once no input has come for `after`.
fn wait(gate: Rc<Gate>, after: Duration, window: &Window, cx: &Context<'_, Shell>) -> Task<()> {
    gate.last_input.set(Some(cx.background_executor().now()));
    cx.spawn_in(window, async move |this, cx| {
        loop {
            let now = cx.background_executor().now();
            let quiet = gate
                .last_input
                .get()
                .map_or(after, |last| now.saturating_duration_since(last));
            let Some(left) = after.checked_sub(quiet).filter(|left| !left.is_zero()) else {
                break;
            };
            cx.background_executor().timer(left).await;
        }
        // fails only once the window is gone
        drop(this.update_in(cx, |shell, window, cx| open(shell, window, cx)));
    })
}

/// Whether a read of the view is still of use to the screensaver.
pub(super) fn wants(shell: &Shell, key: &ViewKey) -> bool {
    shell.screensaver.is_open() && VIEWS.contains(key)
}

/// What the worker tells the shell, for as long as the screensaver shows.
#[expect(clippy::wildcard_enum_match_arm, reason = "every other event")]
pub(super) fn on_event(shell: &mut Shell, event: &Event, cx: &mut Context<'_, Shell>) {
    if !shell.screensaver.is_open() {
        return;
    }
    match event {
        Event::Read(key, body) => on_read(shell, key, body.as_deref().ok(), cx),
        Event::Stale(ViewKey::Departures) => shell.read_view(ViewKey::Departures, cx),
        Event::ChecksStale { queue: true } => shell.read_view(ViewKey::Checks, cx),
        _ => {}
    }
}

/// A view's answer, no body for a failed read.
pub(super) fn on_read(
    shell: &mut Shell,
    key: &ViewKey,
    body: Option<&str>,
    cx: &mut Context<'_, Shell>,
) {
    // a removal waits for the departures read after it, not for one already in flight
    if *key == ViewKey::Departures && shell.tabs.gates.queued(key) {
        return;
    }
    let host = &mut shell.screensaver;
    let Some(showing) = host.showing.as_mut() else {
        return;
    };
    let held = &mut showing.feed;
    // why a craft left is only in the departures, which the list's change can outrun
    let outrun = *key == ViewKey::Sidebar && held.synced;
    if outrun {
        held.expect(ViewKey::Departures);
    }
    if held.answer(key, body)
        && let Some(sidebar) = held.sidebar.as_ref()
    {
        let views = Views {
            sidebar,
            queue: held.queue.as_ref(),
            procs: held.procs.as_ref(),
            armadas: held.armadas.as_ref(),
            departures: held.departures.as_ref(),
        };
        let ships = fleet(&views, &host.section.races);
        held.synced = true;
        showing.view.update(cx, |view, cx| view.sync(&ships, cx));
    }
    if outrun {
        shell.read_view(ViewKey::Departures, cx);
    }
}

/// When a spent usage window resets, the later one if both are.
fn reset(windows: [Option<LimitWindow>; 2], now: u64) -> Option<String> {
    let at = windows
        .into_iter()
        .flatten()
        .filter(|window| window.pct >= 100 && window.resets_at > now)
        .map(|window| window.resets_at)
        .max()?;
    let left = status_bar::spelled(Duration::from_millis(at.saturating_sub(now)));
    Some(format!("IN {}", left.to_uppercase()))
}

/// The screensaver over everything, the dialogs included, or nothing when it does not show.
pub(super) fn layer(shell: &Shell, cx: &mut Context<'_, Shell>) -> Option<AnyElement> {
    let view = &shell.screensaver.showing.as_ref()?.view;
    shell.panes.terminals.hide_all();
    let facts = shell.controller.workspaces().server();
    let resets = reset([facts.five_hour, facts.weekly], status_bar::epoch_ms());
    let lost = shell.link.down();
    view.update(cx, |view, _| {
        view.set_reset(resets);
        if lost {
            view.lose();
        }
    });
    let cover = div()
        .size_full()
        .occlude()
        // keeps the shell's focus in the frame, so what had the keyboard still has it on waking
        .track_focus(&shell.window.focus)
        .child(view.clone())
        .child(waker(cx.weak_entity(), Rc::clone(&shell.screensaver.gate)));
    Some(
        div()
            .size_full()
            .child(deferred(cover).with_priority(usize::MAX))
            .into_any_element(),
    )
}

/// Takes the pointer input that wakes the window.
fn waker(shell: WeakEntity<Shell>, gate: Rc<Gate>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            let (pressed, held) = (shell.clone(), Rc::clone(&gate));
            heard(window, move |_: &MouseDownEvent, window, cx| {
                held.swallow_release.set(true);
                cx.stop_propagation();
                wake(&pressed, window, cx);
            });
            // a tap's release arrives before the next frame is drawn
            let released = Rc::clone(&gate);
            heard(window, move |_: &MouseUpEvent, _, cx| {
                if released.swallow_release.take() {
                    cx.stop_propagation();
                }
            });
            let moved = shell.clone();
            heard(window, move |_: &MouseMoveEvent, window, cx| {
                cx.stop_propagation();
                wake(&moved, window, cx);
            });
            let scrolled = shell;
            heard(window, move |_: &ScrollEvent, window, cx| {
                cx.stop_propagation();
                wake(&scrolled, window, cx);
            });
        },
    )
    .absolute()
}

/// Notes pointer input while the screensaver does not show, for the idle time.
pub(super) fn watcher(shell: &Shell) -> impl IntoElement + use<> {
    let gate = Rc::clone(&shell.screensaver.gate);
    canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            let touch = |gate: &Rc<Gate>| {
                let gate = Rc::clone(gate);
                move |cx: &mut App| gate.last_input.set(Some(cx.background_executor().now()))
            };
            let (pressed, moved, scrolled) = (touch(&gate), touch(&gate), touch(&gate));
            let fresh = Rc::clone(&gate);
            heard(window, move |_: &MouseDownEvent, _, cx| {
                fresh.swallow_release.set(false);
                pressed(cx);
            });
            heard(window, move |_: &MouseMoveEvent, _, cx| moved(cx));
            heard(window, move |_: &ScrollEvent, _, cx| scrolled(cx));
            let released = Rc::clone(&gate);
            heard(window, move |_: &MouseUpEvent, _, cx| {
                if released.swallow_release.take() {
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
}

/// Listen before any element does.
fn heard<E: MouseEvent>(window: &mut Window, on: impl Fn(&E, &mut Window, &mut App) + 'static) {
    window.on_mouse_event(move |event: &E, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            on(event, window, cx);
        }
    });
}

#[cfg(test)]
#[path = "screensaver_tests.rs"]
mod tests;
