use std::path::PathBuf;

use gpui::{
    InputEvent as _, Modifiers, MouseButton, ScrollDelta, TestAppContext, VisualTestContext, point,
    px,
};
use ob_gui_api::Theme;
use ob_terminal_gpui::PaneKind;
use pretty_assertions::assert_eq;

use super::*;
use crate::terminals::Terminals;
use crate::test_ptyd::{Attach, fake_host};

fn shell(cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    let (shell, cx) = super::super::tests::bare_shell(cx);
    cx.simulate_resize(gpui::size(px(1280.0), px(720.0)));
    cx.update(|window, cx| shell.update(cx, |shell, cx| window.focus(&shell.window.focus, cx)));
    cx.run_until_parked();
    (shell, cx)
}

fn start(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| shell.update(cx, |shell, cx| open(shell, window, cx)));
    cx.run_until_parked();
}

fn showing(shell: &Entity<Shell>, cx: &VisualTestContext) -> bool {
    shell.read_with(cx, |shell, _| shell.screensaver.is_open())
}

#[derive(Clone, Copy)]
enum Input {
    Escape,
    Click,
    Move,
    Scroll,
}

/// The input would close the palette or act under the screensaver if it got through.
fn wakes_and_goes_no_further(input: Input, cx: &mut TestAppContext) {
    let (shell, cx) = shell(cx);
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    start(&shell, cx);
    let corner = point(px(5.0), px(700.0));

    match input {
        Input::Escape => cx.simulate_keystrokes("escape"),
        Input::Click => {
            cx.simulate_mouse_down(corner, MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
            cx.simulate_mouse_up(corner, MouseButton::Left, Modifiers::none());
        }
        Input::Move => cx.simulate_mouse_move(corner, None, Modifiers::none()),
        Input::Scroll => cx.simulate_event(ScrollEvent {
            position: corner,
            delta: ScrollDelta::Pixels(point(px(0.0), px(40.0))),
            ..Default::default()
        }),
    }
    cx.run_until_parked();

    assert!(!showing(&shell, cx));
    assert!(cx.update(gpui_component::WindowExt::has_active_dialog));
}

#[gpui::test]
fn a_key_wakes_it_and_goes_no_further(cx: &mut TestAppContext) {
    wakes_and_goes_no_further(Input::Escape, cx);
}

#[gpui::test]
fn a_click_wakes_it_and_goes_no_further(cx: &mut TestAppContext) {
    wakes_and_goes_no_further(Input::Click, cx);
}

#[gpui::test]
fn a_pointer_move_wakes_it_and_goes_no_further(cx: &mut TestAppContext) {
    wakes_and_goes_no_further(Input::Move, cx);
}

#[gpui::test]
fn a_scroll_wakes_it_and_goes_no_further(cx: &mut TestAppContext) {
    wakes_and_goes_no_further(Input::Scroll, cx);
}

#[gpui::test]
fn the_palette_starts_it(cx: &mut TestAppContext) {
    let (shell, cx) = shell(cx);
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    cx.simulate_input("start screensaver");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    assert!(showing(&shell, cx));
}

/// The button's own release must not wake what it started.
#[gpui::test]
fn the_title_bar_button_starts_it(cx: &mut TestAppContext) {
    let (shell, cx) = shell(cx);
    let button = cx.debug_bounds("title-screensaver").expect("a button");

    cx.simulate_click(button.center(), Modifiers::none());
    cx.run_until_parked();

    assert!(showing(&shell, cx));
}

#[gpui::test]
fn a_terminal_underneath_sends_no_frames_while_it_shows(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = PathBuf::from("/tmp").join(format!("obg-saver-{}", std::process::id()));
    std::fs::remove_dir_all(&root).unwrap_or_default();
    fake_host(&root, [Attach::Hold]);
    let (shell, cx) = shell(cx);

    let visible = cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.panes.terminals = Terminals::new(root.clone(), Theme::darcula());
            shell.panes.terminals.ensure("ws1", PaneKind::Claude, cx);
            let before = shell.panes.terminals.is_visible("agent-ws1");
            open(shell, window, cx);
            before
        })
    });
    cx.run_until_parked();
    let after = shell.read_with(cx, |shell, _| shell.panes.terminals.is_visible("agent-ws1"));

    assert_eq!([visible, after], [Some(true), Some(false)]);
    std::fs::remove_dir_all(&root).expect("removes");
}

/// A tap's press and release can both arrive before the woken window draws again.
#[gpui::test]
fn a_quick_tap_leaves_the_next_release_alone(cx: &mut TestAppContext) {
    let (shell, cx) = shell(cx);
    start(&shell, cx);
    let corner = point(px(5.0), px(700.0));

    cx.update(|window, cx| {
        let press = MouseDownEvent {
            position: corner,
            button: MouseButton::Left,
            ..Default::default()
        };
        let release = MouseUpEvent {
            position: corner,
            button: MouseButton::Left,
            ..Default::default()
        };
        window.dispatch_event(press.to_platform_input(), cx);
        window.dispatch_event(release.to_platform_input(), cx);
    });

    assert!(!shell.read_with(cx, |shell, _| {
        shell.screensaver.gate.swallow_release.get()
    }));
}

#[gpui::test]
fn the_keyboard_stays_where_it_was_through_a_show_and_wake(cx: &mut TestAppContext) {
    let (shell, cx) = shell(cx);
    let blurs = Rc::new(Cell::new(0_u32));
    let counted = Rc::clone(&blurs);
    let _watch = cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            cx.on_blur(&shell.window.focus, window, move |_, _, _| {
                counted.set(counted.get().saturating_add(1));
            })
        })
    });
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();

    start(&shell, cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    assert_eq!(blurs.get(), 0);
}

#[gpui::test]
fn a_departures_reply_with_a_newer_read_behind_it_settles_nothing(cx: &mut TestAppContext) {
    let (shell, cx) = shell(cx);
    start(&shell, cx);

    let waiting = shell.update(cx, |shell, cx| {
        let _in_flight = shell.tabs.gates.begin(&ViewKey::Departures);
        let _behind = shell.tabs.gates.begin(&ViewKey::Departures);
        if let Some(showing) = shell.screensaver.showing.as_mut() {
            showing.feed.expect(ViewKey::Departures);
        }
        on_read(shell, &ViewKey::Departures, Some("{}"), cx);

        shell
            .screensaver
            .showing
            .as_ref()
            .map(|showing| showing.feed.waiting.clone())
    });

    assert_eq!(waiting, Some(vec![ViewKey::Departures]));
}

#[test]
fn the_fleet_waits_for_every_view_asked_for() {
    let mut feed = Feed {
        waiting: vec![ViewKey::Sidebar, ViewKey::Departures],
        ..Feed::default()
    };

    let ready = [
        feed.answer(&ViewKey::Sidebar, Some("{}")),
        feed.answer(&ViewKey::Apps, None),
        feed.answer(&ViewKey::Departures, None),
    ];

    assert_eq!(ready, [false, false, true]);
}

#[gpui::test]
fn it_starts_only_once_input_has_stopped_for_the_idle_time(cx: &mut TestAppContext) {
    let (shell, cx) = shell(cx);
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.screensaver.idle_after = Some(Duration::from_secs(300));
            arm(shell, window, cx);
        });
    });
    let wait = |cx: &mut VisualTestContext, secs| {
        cx.executor().advance_clock(Duration::from_secs(secs));
        cx.run_until_parked();
    };

    wait(cx, 240);
    cx.simulate_mouse_move(point(px(50.0), px(50.0)), None, Modifiers::none());
    wait(cx, 240);
    let after_input = showing(&shell, cx);
    wait(cx, 60);

    assert_eq!([after_input, showing(&shell, cx)], [false, true]);
}

#[test]
fn a_spent_window_says_when_it_resets() {
    let said = [(99, 10_000), (100, 7_300_000), (100, 500)].map(|(pct, resets_at)| {
        let window = LimitWindow {
            pct,
            resets_at,
            projected: None,
            risk: None,
        };
        reset([Some(window), None], 1000)
    });

    assert_eq!(said, [None, Some("IN 2H1M".to_owned()), None]);
}
