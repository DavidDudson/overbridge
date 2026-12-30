//! The browser as a shell pane (`ob_gui_api::Pane`): state and logic only, the toolkit draws `BrowserView`.
//!
//! It never touches the browser process: the host drains CDP [`Request`]s with [`BrowserPane::take_requests`] and feeds frames to [`BrowserPane::frame`].
//! `Pane` has no clock or visibility, so the shell calls [`BrowserPane::tick`] and [`BrowserPane::shown`]. Built only when the GUI browser flag is on; nothing builds one by default.

use std::sync::Arc;

use ob_gui_api::{Key, KeyOutcome, Modifiers as ShellModifiers, Pane, Size};
use serde_json::{Value, json};

use crate::emulation::{Emulation, clear_requests};
use crate::input::{
    KeyEvent, KeyKind, Modifiers, MouseEvent, Request, Viewport, cast_request, copy_request,
    key_request, mouse_request, normalize_url, paste_request,
};
use crate::screencast::{CastCommand, CastEvent, Screencast, ScreencastConfig};
use crate::{Button, MouseKind};

#[derive(Clone, Debug)]
pub struct Frame {
    pub session_id: i64,
    /// JPEG as Chromium sent it; the toolkit decodes it.
    pub jpeg: Arc<[u8]>,
    /// CSS pixels, from the frame's metadata, for mapping clicks.
    pub page: Size,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserView {
    pub title: String,
    pub address: String,
    pub editing: bool,
    /// Why something was refused, such as an address that is not one.
    pub notice: Option<&'static str>,
    pub frame: Option<Arc<[u8]>>,
}

#[derive(Debug)]
pub struct BrowserPane {
    cast: Screencast,
    now_ms: u64,
    size: Option<Size>,
    page: Size,
    address: String,
    draft: String,
    editing: bool,
    notice: Option<&'static str>,
    typed: Option<String>,
    frame: Option<Arc<[u8]>>,
    outbox: Vec<Request>,
    emulation: Option<Emulation>,
    /// An agent is using the page: what the user does is not sent to it.
    locked: bool,
    /// Buttons down on the page, whose releases are owed even once locked.
    pressed: Vec<Button>,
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
            typed: None,
            frame: None,
            outbox: Vec::new(),
            emulation: None,
            locked: false,
            pressed: Vec::new(),
        }
    }

    /// Keeps the user's input off the page while an agent uses it.
    pub const fn lock(&mut self, locked: bool) {
        self.locked = locked;
    }

    #[must_use]
    pub const fn locked(&self) -> bool {
        self.locked
    }

    /// Oldest first.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.outbox)
    }

    /// `None` is the pane's own size; sent with the next pump.
    pub fn emulate(&mut self, emulation: Option<Emulation>) {
        self.emulation = emulation;

        match emulation {
            Some(size) => self.outbox.extend(size.requests()),
            None => self.outbox.extend(clear_requests()),
        }
    }

    /// Queues the emulation again, for a page that has not had it.
    pub(crate) fn emulate_again(&mut self) {
        if let Some(size) = self.emulation {
            self.outbox.extend(size.requests());
        }
    }

    pub fn shown(&mut self, visible: bool) {
        self.cast(CastEvent::Visible(visible));
    }

    /// Lets the stream drop to its idle rate and releases a held ack.
    pub fn tick(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
        self.cast(CastEvent::Tick);
    }

    pub fn navigated(&mut self, address: &str) {
        address.clone_into(&mut self.address);
    }

    /// Returns whether `text` is an address the browser may open.
    pub fn navigate(&mut self, text: &str) -> bool {
        let Some(url) = normalize_url(text).filter(|_| !self.locked) else {
            return false;
        };

        self.send("Page.navigate", json!({ "url": url }));
        self.address = url;

        true
    }

    pub fn back(&mut self) {
        self.send(
            "Runtime.evaluate",
            json!({ "expression": "history.back()" }),
        );
    }

    pub fn forward(&mut self) {
        self.send(
            "Runtime.evaluate",
            json!({ "expression": "history.forward()" }),
        );
    }

    pub fn reload(&mut self) {
        self.send("Page.reload", json!({}));
    }

    /// Inserts the host's clipboard text; headless Chromium has a clipboard of its own.
    pub fn paste(&mut self, text: &str) {
        let request = paste_request(text);
        self.send(request.method, request.params);
    }

    /// Asks for the selection, which the bridge hands back as copied text.
    pub fn copy(&mut self) {
        let request = copy_request();
        self.send(request.method, request.params);
    }

    /// As [`Pane::key`], with the text the host's keyboard layout says the key types.
    pub fn key_typing(&mut self, key: &Key, typed: Option<&str>) -> KeyOutcome {
        self.typed = typed
            .filter(|typed| !typed.chars().any(char::is_control))
            .map(str::to_owned);
        let outcome = self.key(key);
        self.typed = None;

        outcome
    }

    fn send(&mut self, method: &'static str, params: Value) {
        if self.locked {
            return;
        }

        self.cast(CastEvent::Input);
        self.outbox.push(Request { method, params });
    }

    /// The frame's acknowledgement is queued when one is due.
    pub fn frame(&mut self, frame: Frame) {
        let session_id = frame.session_id;
        let painted = self.cast(CastEvent::Frame { session_id });

        self.page = frame.page;

        if painted {
            self.frame = Some(frame.jpeg);
        }
    }

    /// A point of the pane on the page; none before the pane has a size.
    #[must_use]
    pub fn page_point(&self, left: u32, top: u32) -> Option<(u32, u32)> {
        self.viewport().map(|view| view.page_point(left, top))
    }

    fn viewport(&self) -> Option<Viewport> {
        self.size.map(|size| Viewport {
            pane_width: size.width,
            pane_height: size.height,
            page_width: self.page.width,
            page_height: self.page.height,
        })
    }

    /// In the pane's pixels.
    pub fn mouse(&mut self, event: MouseEvent) {
        let Some(view) = self.viewport() else {
            return;
        };

        let owed = event.kind == MouseKind::Released && self.pressed.contains(&event.button);

        if self.streaming() && (!self.locked || owed) {
            match event.kind {
                MouseKind::Pressed => self.pressed.push(event.button),
                MouseKind::Released => self.pressed.retain(|button| *button != event.button),
                MouseKind::Moved | MouseKind::Wheel { .. } => {}
            }
            self.cast(CastEvent::Input);
            self.outbox.push(mouse_request(view, event));
        }
    }

    pub(crate) const fn streaming(&self) -> bool {
        self.cast.streaming()
    }

    /// Returns whether a frame is to be painted.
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
                Some(url) if !self.locked => {
                    self.outbox.push(Request {
                        method: "Page.navigate",
                        params: json!({ "url": url }),
                    });
                    self.address = url;
                    self.draft.clear();
                    self.editing = false;
                    self.notice = None;
                }
                Some(_) => self.notice = Some("locked while an agent uses the browser"),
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
        let name = match self.typed.take() {
            Some(typed) if name.chars().count() == 1 => typed,
            _ => name,
        };
        let text = (name.chars().count() == 1).then_some(name.as_str());

        if self.locked {
            return KeyOutcome::Consumed;
        }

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

fn name_typed(name: &str, shift: bool) -> String {
    match (shift, name.chars().next()) {
        (true, Some(only)) => shifted(only).to_string(),
        _ => name.to_owned(),
    }
}

/// Select all, copy, cut, paste, undo, redo go to the page; every other Ctrl or Super chord is the shell's, so the keyboard can always leave the pane.
const EDITING_CHORDS: [&str; 6] = ["a", "c", "x", "v", "z", "y"];

/// US layout.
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
        if focused {
            self.cast(CastEvent::Input);
        }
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
    use serde_json::json;

    use super::*;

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

    /// Visible, with the start request already drained.
    fn live() -> BrowserPane {
        let mut pane = pane();

        pane.shown(true);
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
    fn a_key_types_what_the_layout_says_and_the_clipboard_crosses() {
        let mut pane = live();
        let two = Key {
            name: "2".to_owned(),
            modifiers: ShellModifiers::SHIFT,
        };

        pane.key_typing(&two, Some("\""));
        pane.paste("hi");

        let sent = sent(&mut pane);

        assert_eq!(sent[0].1["text"], json!("\""));
        assert_eq!(sent[2], ("Input.insertText", json!({"text": "hi"})));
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
    fn a_hidden_pane_asks_for_nothing_and_a_shown_one_starts_the_stream() {
        let mut pane = pane();

        pane.focus_changed(true);
        assert_eq!(sent(&mut pane), []);

        pane.shown(true);
        assert_eq!(
            sent(&mut pane),
            [(
                "Page.startScreencast",
                json!({"format": "jpeg", "quality": 70, "maxWidth": 1920, "maxHeight": 1080})
            )]
        );

        pane.shown(false);
        assert_eq!(sent(&mut pane), [("Page.stopScreencast", json!({}))]);
    }

    #[test]
    fn a_button_down_when_the_agent_starts_is_still_released() {
        let mut pane = live();
        let click = |kind, button| MouseEvent {
            kind,
            left: 10,
            top: 10,
            button,
            held: Button::None,
            clicks: 1,
            modifiers: Modifiers::NONE,
        };
        pane.mouse(click(MouseKind::Pressed, Button::Left));
        pane.mouse(click(MouseKind::Pressed, Button::Right));
        pane.take_requests();
        pane.lock(true);

        pane.mouse(click(MouseKind::Released, Button::Right));
        pane.mouse(click(MouseKind::Released, Button::Left));
        pane.mouse(click(MouseKind::Released, Button::Left));

        assert_eq!(sent(&mut pane).len(), 2);
    }

    #[test]
    fn while_an_agent_drives_no_input_of_the_user_reaches_the_page() {
        let mut pane = live();
        pane.focus_changed(true);
        pane.take_requests();
        pane.lock(true);

        pane.back();
        pane.reload();
        pane.paste("secret");
        pane.mouse(MouseEvent {
            kind: MouseKind::Pressed,
            left: 10,
            top: 10,
            button: Button::Left,
            held: Button::Left,
            clicks: 1,
            modifiers: Modifiers::NONE,
        });
        let typed = pane.key(&key("a"));
        let navigated = pane.navigate("localhost:3000");

        assert_eq!(sent(&mut pane), []);
        assert_eq!(typed, KeyOutcome::Consumed);
        assert_eq!(navigated, false);

        pane.lock(false);
        pane.reload();

        assert_eq!(sent(&mut pane), [("Page.reload", json!({}))]);
    }

    #[test]
    fn the_toolbar_moves_the_page_and_refuses_a_bad_address() {
        let mut pane = live();

        pane.back();
        pane.forward();
        pane.reload();

        assert_eq!(pane.navigate("javascript:alert(1)"), false);
        assert_eq!(pane.navigate("localhost:3000"), true);
        assert_eq!(
            sent(&mut pane),
            [
                ("Runtime.evaluate", json!({"expression": "history.back()"})),
                (
                    "Runtime.evaluate",
                    json!({"expression": "history.forward()"})
                ),
                ("Page.reload", json!({})),
                ("Page.navigate", json!({"url": "http://localhost:3000"})),
            ]
        );
        assert_eq!(pane.view().address, "http://localhost:3000");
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
