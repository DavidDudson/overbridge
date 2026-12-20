//! The browser as a shell pane: state and logic only, so the toolkit draws `BrowserView` and nothing else.
//!
//! The pane implements `ob_gui_api::Pane`. It never touches the browser process: what it wants sent is queued as CDP
//! [`Request`]s for the host to drain with [`BrowserPane::take_requests`], and what the browser sent comes in through
//! [`BrowserPane::frame`]. The `Pane` trait has no clock or visibility, so the shell calls [`BrowserPane::tick`] and
//! [`BrowserPane::shown`]. The pane is constructed only when the GUI browser flag is on; nothing builds one by default.

use std::sync::Arc;

use ob_gui_api::{Key, KeyOutcome, Modifiers as ShellModifiers, Pane, Size};
use serde_json::json;

use crate::emulation::{Emulation, clear_requests};
use crate::input::{
    KeyEvent, KeyKind, Modifiers, MouseEvent, Request, Viewport, cast_request, key_request,
    mouse_request, normalize_url,
};
use crate::screencast::{CastCommand, CastEvent, Screencast, ScreencastConfig};

/// One decoded-later frame from the browser.
#[derive(Clone, Debug)]
pub struct Frame {
    pub session_id: i64,
    /// The JPEG as Chromium sent it; the toolkit decodes it.
    pub jpeg: Arc<[u8]>,
    /// The page's size in CSS pixels, from the frame's metadata, for mapping clicks.
    pub page: Size,
}

/// What the toolkit draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserView {
    pub title: String,
    /// The address bar's text.
    pub address: String,
    /// The address bar has the keyboard.
    pub editing: bool,
    /// One line for the user when something was refused, such as an address that is not one.
    pub notice: Option<&'static str>,
    pub frame: Option<Arc<[u8]>>,
}

/// The browser's pane.
#[derive(Debug)]
pub struct BrowserPane {
    cast: Screencast,
    now_ms: u64,
    size: Option<Size>,
    page: Size,
    address: String,
    /// What is being typed while the address bar has the keyboard.
    draft: String,
    editing: bool,
    notice: Option<&'static str>,
    frame: Option<Arc<[u8]>>,
    outbox: Vec<Request>,
}

impl BrowserPane {
    #[must_use]
    pub const fn new(config: ScreencastConfig) -> Self {
        Self {
            cast: Screencast::new(config),
            now_ms: 0,
            size: None,
            page: Size {
                width: config.max_width,
                height: config.max_height,
            },
            address: String::new(),
            draft: String::new(),
            editing: false,
            notice: None,
            frame: None,
            outbox: Vec::new(),
        }
    }

    /// The requests queued since the last call, oldest first.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.outbox)
    }

    /// Lays the page out at `emulation`, or back at the pane's own size with `None`; sent with the next pump.
    pub fn emulate(&mut self, emulation: Option<Emulation>) {
        match emulation {
            Some(size) => self.outbox.extend(size.requests()),
            None => self.outbox.extend(clear_requests()),
        }
    }

    /// The pane's tab is shown or hidden.
    pub fn shown(&mut self, visible: bool) {
        self.cast(CastEvent::Visible(visible));
    }

    /// Time passed; lets the stream drop to its idle rate and releases a held ack.
    pub fn tick(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
        self.cast(CastEvent::Tick);
    }

    /// The page's address changed, as the browser reports it.
    pub fn navigated(&mut self, address: &str) {
        address.clone_into(&mut self.address);
    }

    /// Chromium sent a frame: the pane keeps it for `view` and queues its acknowledgement when one is due.
    pub fn frame(&mut self, frame: Frame) {
        let session_id = frame.session_id;
        let painted = self.cast(CastEvent::Frame { session_id });

        self.page = frame.page;

        if painted {
            self.frame = Some(frame.jpeg);
        }
    }

    /// A mouse event at a point of the pane, in the pane's pixels.
    pub fn mouse(&mut self, event: MouseEvent) {
        let Some(size) = self.size else {
            return;
        };

        if self.streaming() {
            self.cast(CastEvent::Input);
            self.outbox.push(mouse_request(
                Viewport {
                    pane_width: size.width,
                    pane_height: size.height,
                    page_width: self.page.width,
                    page_height: self.page.height,
                },
                event,
            ));
        }
    }

    const fn streaming(&self) -> bool {
        self.cast.streaming()
    }

    /// Steps the screencast and queues what it asks for; whether a frame is to be painted.
    fn cast(&mut self, event: CastEvent) -> bool {
        let mut painted = false;

        for command in self.cast.step(event, self.now_ms) {
            if command == CastCommand::Paint {
                painted = true;
            } else if let Some(request) = cast_request(command) {
                self.outbox.push(request);
            }
        }

        painted
    }

    fn edit_address(&mut self, key: &Key) -> KeyOutcome {
        let chord = key.modifiers.contains(ShellModifiers::CTRL)
            || key.modifiers.contains(ShellModifiers::ALT)
            || key.modifiers.contains(ShellModifiers::SUPER);

        if chord {
            return KeyOutcome::Ignored;
        }

        match key.name.as_str() {
            "enter" => match normalize_url(&self.draft) {
                Some(url) => {
                    self.outbox.push(Request {
                        method: "Page.navigate",
                        params: json!({ "url": url }),
                    });
                    self.address = url;
                    self.draft.clear();
                    self.editing = false;
                    self.notice = None;
                }
                None => self.notice = Some("not an address the browser may open"),
            },
            "escape" => {
                self.draft.clear();
                self.editing = false;
                self.notice = None;
            }
            "backspace" => {
                self.draft.pop();
            }
            name if name.chars().count() == 1 && !key.modifiers.contains(ShellModifiers::CTRL) => {
                self.draft.push_str(&name_typed(
                    name,
                    key.modifiers.contains(ShellModifiers::SHIFT),
                ));
            }
            _ => {}
        }

        KeyOutcome::Consumed
    }

    fn forward_key(&mut self, key: &Key) -> KeyOutcome {
        let chord = key.modifiers.contains(ShellModifiers::SUPER)
            || (key.modifiers.contains(ShellModifiers::CTRL)
                && !EDITING_CHORDS.contains(&key.name.as_str()));

        if chord {
            return KeyOutcome::Ignored;
        }

        let Some((name, code)) = page_key(&key.name, key.modifiers.contains(ShellModifiers::SHIFT))
        else {
            return KeyOutcome::Ignored;
        };
        let modifiers = [
            (ShellModifiers::CTRL, Modifiers::CTRL),
            (ShellModifiers::ALT, Modifiers::ALT),
            (ShellModifiers::SHIFT, Modifiers::SHIFT),
            (ShellModifiers::SUPER, Modifiers::META),
        ]
        .into_iter()
        .filter(|(shell, _)| key.modifiers.contains(*shell))
        .fold(Modifiers::NONE, |held, (_, cdp)| held.with(cdp));
        let text = (name.chars().count() == 1).then_some(name.as_str());

        self.cast(CastEvent::Input);

        for kind in [KeyKind::Down, KeyKind::Up] {
            self.outbox.push(key_request(KeyEvent {
                kind,
                key: &name,
                code: &code,
                text,
                modifiers,
            }));
        }

        KeyOutcome::Consumed
    }
}

/// What a single-character key name types, shifted or not.
fn name_typed(name: &str, shift: bool) -> String {
    match (shift, name.chars().next()) {
        (true, Some(only)) => shifted(only).to_string(),
        _ => name.to_owned(),
    }
}

/// Ctrl chords the page gets (select all, copy, cut, paste, undo, redo); every other Ctrl or Super chord is the shell's,
/// so the keyboard can always leave the pane.
const EDITING_CHORDS: [&str; 6] = ["a", "c", "x", "v", "z", "y"];

/// The character a shifted US-layout key types.
fn shifted(only: char) -> char {
    const PAIRS: &str = "1!2@3#4$5%6^7&8*9(0)-_=+[{]}\\|;:'\"`~,<.>/?";
    let mut chars = PAIRS.chars();

    while let (Some(base), Some(top)) = (chars.next(), chars.next()) {
        if base == only {
            return top;
        }
    }

    only.to_ascii_uppercase()
}

/// The DOM `key` and `code` for a shell key name, or `None` for a key the page does not get.
fn page_key(name: &str, shift: bool) -> Option<(String, String)> {
    let named = match name {
        "enter" => "Enter",
        "escape" => "Escape",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "space" => " ",
        _ => "",
    };

    if named == " " {
        return Some((" ".to_owned(), "Space".to_owned()));
    }

    if !named.is_empty() {
        return Some((named.to_owned(), named.to_owned()));
    }

    let mut chars = name.chars();
    let (Some(only), None) = (chars.next(), chars.next()) else {
        return None;
    };
    let code = if only.is_ascii_alphabetic() {
        format!("Key{}", only.to_ascii_uppercase())
    } else if only.is_ascii_digit() {
        format!("Digit{only}")
    } else {
        String::new()
    };
    let key = if shift {
        shifted(only).to_string()
    } else {
        only.to_string()
    };

    Some((key, code))
}

impl Pane<BrowserView> for BrowserPane {
    fn title(&self) -> String {
        "browser".to_owned()
    }

    fn focus_changed(&mut self, focused: bool) {
        self.cast(CastEvent::Focus(focused));
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        if self.editing {
            self.edit_address(key)
        } else if key.modifiers.contains(ShellModifiers::CTRL) && key.name == "l" {
            self.editing = true;
            self.draft.clear();
            self.notice = None;

            KeyOutcome::Consumed
        } else if self.streaming() {
            self.forward_key(key)
        } else {
            KeyOutcome::Ignored
        }
    }

    fn resized(&mut self, size: Size) {
        self.size = Some(size);
    }

    fn view(&mut self) -> BrowserView {
        BrowserView {
            title: self.title(),
            address: if self.editing {
                self.draft.clone()
            } else {
                self.address.clone()
            },
            editing: self.editing,
            notice: self.notice,
            frame: self.frame.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;
    use crate::input::{Button, MouseKind};

    fn key(name: &str) -> Key {
        Key {
            name: name.to_owned(),
            modifiers: ShellModifiers::NONE,
        }
    }

    fn pane() -> BrowserPane {
        let mut pane = BrowserPane::new(ScreencastConfig::default());

        pane.resized(Size {
            width: 500,
            height: 300,
        });

        pane
    }

    /// Visible and focused, with the start request already drained.
    fn live() -> BrowserPane {
        let mut pane = pane();

        pane.shown(true);
        pane.focus_changed(true);
        pane.take_requests();

        pane
    }

    fn sent(pane: &mut BrowserPane) -> Vec<(&'static str, Value)> {
        pane.take_requests()
            .into_iter()
            .map(|request| (request.method, request.params))
            .collect()
    }

    #[test]
    fn a_viewport_is_queued_for_the_page_and_cleared_with_none() {
        let mut pane = pane();

        pane.emulate(Some(Emulation::new(390, 844, true)));
        pane.emulate(None);

        assert_eq!(
            sent(&mut pane),
            [
                (
                    "Emulation.setDeviceMetricsOverride",
                    json!({"width": 390, "height": 844, "deviceScaleFactor": 0, "mobile": true})
                ),
                (
                    "Emulation.setTouchEmulationEnabled",
                    json!({"enabled": true, "maxTouchPoints": 5})
                ),
                ("Emulation.clearDeviceMetricsOverride", json!({})),
                (
                    "Emulation.setTouchEmulationEnabled",
                    json!({"enabled": false})
                ),
            ]
        );
    }

    fn jpeg(session_id: i64) -> Frame {
        Frame {
            session_id,
            jpeg: Arc::from(vec![0xff, 0xd8]),
            page: Size {
                width: 1000,
                height: 600,
            },
        }
    }

    #[test]
    fn a_hidden_pane_asks_for_nothing_and_a_shown_focused_one_starts_the_stream() {
        let mut pane = pane();

        pane.focus_changed(true);
        assert_eq!(sent(&mut pane), []);

        pane.shown(true);
        assert_eq!(
            sent(&mut pane),
            [(
                "Page.startScreencast",
                json!({"format": "jpeg", "quality": 70, "maxWidth": 1920, "maxHeight": 1080, "everyNthFrame": 6})
            )]
        );

        pane.shown(false);
        assert_eq!(sent(&mut pane), [("Page.stopScreencast", json!({}))]);
    }

    #[test]
    fn a_frame_is_kept_for_the_view_and_acked() {
        let mut pane = live();

        pane.tick(1_000);
        pane.frame(jpeg(7));

        assert_eq!(
            sent(&mut pane),
            [("Page.screencastFrameAck", json!({"sessionId": 7}))]
        );
        assert_eq!(pane.view().frame.as_deref(), Some(&[0xff, 0xd8][..]));
    }

    #[test]
    fn a_frame_arriving_while_hidden_is_dropped() {
        let mut pane = live();

        pane.shown(false);
        pane.take_requests();
        pane.frame(jpeg(7));

        assert_eq!(sent(&mut pane), []);
        assert_eq!(pane.view().frame, None);
    }

    #[test]
    fn the_address_bar_navigates_to_a_good_address_and_refuses_a_bad_one() {
        let mut pane = live();
        let ctrl_l = Key {
            name: "l".to_owned(),
            modifiers: ShellModifiers::CTRL,
        };

        assert_eq!(pane.key(&ctrl_l), KeyOutcome::Consumed);

        for typed in "javascript:alert(1)".chars() {
            pane.key(&key(&typed.to_string()));
        }
        pane.key(&key("enter"));

        assert_eq!(sent(&mut pane), []);
        assert_eq!(
            (pane.view().editing, pane.view().notice),
            (true, Some("not an address the browser may open"))
        );

        for _ in 0.."javascript:alert(1)".len() {
            pane.key(&key("backspace"));
        }
        for typed in "example.com".chars() {
            pane.key(&key(&typed.to_string()));
        }
        pane.key(&key("enter"));

        assert_eq!(
            sent(&mut pane),
            [("Page.navigate", json!({"url": "https://example.com"}))]
        );
        assert_eq!(pane.view().address, "https://example.com");
        assert_eq!(pane.view().editing, false);
    }

    #[test]
    fn a_page_key_goes_down_and_up_and_a_key_with_no_stream_is_left_to_the_shell() {
        let mut idle = pane();

        assert_eq!(idle.key(&key("a")), KeyOutcome::Ignored);

        let mut pane = live();

        assert_eq!(pane.key(&key("a")), KeyOutcome::Consumed);
        assert_eq!(
            sent(&mut pane),
            [
                (
                    "Input.dispatchKeyEvent",
                    json!({"type": "keyDown", "key": "a", "code": "KeyA", "modifiers": 0, "text": "a", "windowsVirtualKeyCode": 65})
                ),
                (
                    "Input.dispatchKeyEvent",
                    json!({"type": "keyUp", "key": "a", "code": "KeyA", "modifiers": 0, "windowsVirtualKeyCode": 65})
                ),
            ]
        );
        assert_eq!(pane.key(&key("f5")), KeyOutcome::Ignored);
    }

    #[test]
    fn space_and_shifted_symbols_type_and_shell_chords_stay_the_shells() {
        let mut pane = live();
        let chord = |name: &str, modifiers| Key {
            name: name.to_owned(),
            modifiers,
        };

        assert_eq!(pane.key(&key("space")), KeyOutcome::Consumed);
        assert_eq!(
            pane.key(&chord("1", ShellModifiers::SHIFT)),
            KeyOutcome::Consumed
        );
        assert_eq!(
            pane.key(&chord("w", ShellModifiers::CTRL)),
            KeyOutcome::Ignored
        );
        assert_eq!(
            pane.key(&chord("a", ShellModifiers::CTRL)),
            KeyOutcome::Consumed
        );

        let typed: Vec<Value> = sent(&mut pane)
            .into_iter()
            .filter(|request| request.1["type"] == json!("keyDown"))
            .map(|request| request.1["text"].clone())
            .collect();

        assert_eq!(typed, [json!(" "), json!("!")]);
    }

    #[test]
    fn chords_leave_the_address_bar_to_the_shell() {
        let mut pane = live();
        let ctrl_l = Key {
            name: "l".to_owned(),
            modifiers: ShellModifiers::CTRL,
        };
        let super_t = Key {
            name: "t".to_owned(),
            modifiers: ShellModifiers::SUPER,
        };

        pane.key(&ctrl_l);

        assert_eq!(pane.key(&super_t), KeyOutcome::Ignored);
        assert_eq!(pane.view().address, "");
    }

    #[test]
    fn escape_drops_the_draft_and_a_redirect_still_updates_the_address() {
        let mut pane = live();
        let ctrl_l = Key {
            name: "l".to_owned(),
            modifiers: ShellModifiers::CTRL,
        };

        pane.navigated("https://a.test");
        pane.key(&ctrl_l);
        pane.key(&key("x"));
        pane.navigated("https://b.test");
        assert_eq!(pane.view().address, "x");

        pane.key(&key("escape"));

        assert_eq!(pane.view().address, "https://b.test");
    }

    #[test]
    fn a_click_is_scaled_onto_the_page_the_last_frame_reported() {
        let mut pane = live();

        pane.tick(1_000);
        pane.frame(jpeg(1));
        pane.take_requests();
        pane.mouse(MouseEvent {
            kind: MouseKind::Pressed,
            left: 250,
            top: 150,
            button: Button::Left,
            held: Button::Left,
            clicks: 1,
            modifiers: Modifiers::NONE,
        });

        let requests = sent(&mut pane);

        assert_eq!(requests[0].1["x"], json!(500));
        assert_eq!(requests[0].1["y"], json!(300));
    }
}
