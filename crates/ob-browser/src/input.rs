//! The panel's input as CDP requests: mouse and keys from the pane, paste, copy, the address bar and the screencast commands.
//!
//! Everything returns a [`Request`] (a method and its params); the caller gives it an id with [`encode`](crate::encode)
//! and writes it. Nothing here touches a process or the clock.

use serde_json::{Value, json};

use crate::screencast::CastCommand;

/// One CDP request without its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub method: &'static str,
    pub params: Value,
}

/// The modifier keys held during an event, in CDP's own bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const NONE: Self = Self(0);
    pub const ALT: Self = Self(1);
    pub const CTRL: Self = Self(2);
    pub const META: Self = Self(4);
    pub const SHIFT: Self = Self(8);

    /// Both sets of keys held.
    #[must_use]
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    const fn has(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    None,
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseKind {
    Pressed,
    Released,
    Moved,
    /// A scroll by this many page pixels, down and right positive.
    Wheel {
        delta_x: i32,
        delta_y: i32,
    },
}

/// A mouse event at a point of the pane, in the pane's pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseEvent {
    pub kind: MouseKind,
    pub left: u32,
    pub top: u32,
    pub button: Button,
    /// The button held down while this event happens, so a move with it down is a drag.
    pub held: Button,
    pub clicks: u8,
    pub modifiers: Modifiers,
}

/// How the pane's pixels map onto the page's: the streamed frame is scaled to the pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    pub pane_width: u32,
    pub pane_height: u32,
    pub page_width: u32,
    pub page_height: u32,
}

impl Viewport {
    /// A pane pixel as a page pixel, clamped to the page's last pixel.
    fn page_point(self, left: u32, top: u32) -> (u32, u32) {
        let scale = |value: u32, pane: u32, page: u32| {
            u64::from(value.min(pane))
                .saturating_mul(u64::from(page))
                .checked_div(u64::from(pane))
                .map_or(0, |scaled| u32::try_from(scaled).unwrap_or(u32::MAX))
        };

        (
            scale(left, self.pane_width, self.page_width).min(self.page_width.saturating_sub(1)),
            scale(top, self.pane_height, self.page_height).min(self.page_height.saturating_sub(1)),
        )
    }
}

/// `Input.dispatchMouseEvent` for `event`.
#[must_use]
pub fn mouse_request(viewport: Viewport, event: MouseEvent) -> Request {
    let (left, top) = viewport.page_point(event.left, event.top);
    let (kind, delta_x, delta_y) = match event.kind {
        MouseKind::Pressed => ("mousePressed", 0, 0),
        MouseKind::Released => ("mouseReleased", 0, 0),
        MouseKind::Moved => ("mouseMoved", 0, 0),
        MouseKind::Wheel { delta_x, delta_y } => ("mouseWheel", delta_x, delta_y),
    };
    let button = match event.button {
        Button::None => "none",
        Button::Left => "left",
        Button::Middle => "middle",
        Button::Right => "right",
    };

    let buttons = match event.held {
        Button::None => 0,
        Button::Left => 1,
        Button::Right => 2,
        Button::Middle => 4,
    };

    Request {
        method: "Input.dispatchMouseEvent",
        params: json!({
            "type": kind,
            "x": left,
            "y": top,
            "button": button,
            "buttons": buttons,
            "clickCount": event.clicks,
            "modifiers": event.modifiers.0,
            "deltaX": delta_x,
            "deltaY": delta_y,
        }),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyKind {
    Down,
    Up,
}

/// A key event: `key` and `code` are the DOM names (`"a"`, `"KeyA"`, `"Enter"`), `text` what it types, if anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent<'a> {
    pub kind: KeyKind,
    pub key: &'a str,
    pub code: &'a str,
    pub text: Option<&'a str>,
    pub modifiers: Modifiers,
}

/// The Windows virtual key code Chromium wants for the keys that edit or move, which `key` alone does not drive.
fn virtual_key(key: &str) -> Option<u32> {
    let mut chars = key.chars();

    if let (Some(only), None) = (chars.next(), chars.next())
        && only.is_ascii_alphanumeric()
    {
        return Some(u32::from(only.to_ascii_uppercase()));
    }

    Some(match key {
        "Backspace" => 8,
        "Tab" => 9,
        "Enter" => 13,
        "Escape" => 27,
        "PageUp" => 33,
        "PageDown" => 34,
        "End" => 35,
        "Home" => 36,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "Delete" => 46,
        _ => return None,
    })
}

/// The editing command Chromium runs for a shortcut key; without it a raw key down does nothing in a page.
fn editing_command(key: &str, shift: bool) -> Option<&'static str> {
    match (key.to_ascii_lowercase().as_str(), shift) {
        ("a", _) => Some("selectAll"),
        ("c", _) => Some("copy"),
        ("x", _) => Some("cut"),
        ("v", _) => Some("paste"),
        ("z", false) => Some("undo"),
        ("z", true) | ("y", _) => Some("redo"),
        _ => None,
    }
}

/// `Input.dispatchKeyEvent` for `event`. A printable key types its text unless ctrl (without alt, which `AltGr` sends) or
/// meta is held; those are shortcuts, and the editing ones carry their command.
#[must_use]
pub fn key_request(event: KeyEvent<'_>) -> Request {
    let shortcut = (event.modifiers.has(Modifiers::CTRL) && !event.modifiers.has(Modifiers::ALT))
        || event.modifiers.has(Modifiers::META);
    let text = event
        .text
        .or_else(|| (event.key == "Enter").then_some("\r"))
        .filter(|_| !shortcut && event.kind == KeyKind::Down);
    let kind = match (event.kind, text) {
        (KeyKind::Up, _) => "keyUp",
        (KeyKind::Down, Some(_)) => "keyDown",
        (KeyKind::Down, None) => "rawKeyDown",
    };
    let mut params = serde_json::Map::new();

    params.insert("type".to_owned(), json!(kind));
    params.insert("key".to_owned(), json!(event.key));
    params.insert("code".to_owned(), json!(event.code));
    params.insert("modifiers".to_owned(), json!(event.modifiers.0));

    if let Some(typed) = text {
        params.insert("text".to_owned(), json!(typed));
    }

    if let Some(code) = virtual_key(event.key) {
        params.insert("windowsVirtualKeyCode".to_owned(), json!(code));
    }

    if shortcut
        && event.kind == KeyKind::Down
        && let Some(command) = editing_command(event.key, event.modifiers.has(Modifiers::SHIFT))
    {
        params.insert("commands".to_owned(), json!([command]));
    }

    Request {
        method: "Input.dispatchKeyEvent",
        params: Value::Object(params),
    }
}

/// Paste `text` at the caret: the host's clipboard is read by the caller, the page never sees it as a key.
#[must_use]
pub fn paste_request(text: &str) -> Request {
    Request {
        method: "Input.insertText",
        params: json!({ "text": text }),
    }
}

/// Ask for the page's selected text, to put on the host's clipboard.
#[must_use]
pub fn copy_request() -> Request {
    Request {
        method: "Runtime.evaluate",
        params: json!({ "expression": "String(window.getSelection())", "returnByValue": true }),
    }
}

/// The request for a screencast command; `None` for `Paint`, which is the caller's own work.
#[must_use]
pub fn cast_request(command: CastCommand) -> Option<Request> {
    match command {
        CastCommand::Start {
            every_nth_frame,
            quality,
            max_width,
            max_height,
        } => Some(Request {
            method: "Page.startScreencast",
            params: json!({
                "format": "jpeg",
                "quality": quality,
                "maxWidth": max_width,
                "maxHeight": max_height,
                "everyNthFrame": every_nth_frame,
            }),
        }),
        CastCommand::Stop => Some(Request {
            method: "Page.stopScreencast",
            params: json!({}),
        }),
        CastCommand::Ack { session_id } => Some(Request {
            method: "Page.screencastFrameAck",
            params: json!({ "sessionId": session_id }),
        }),
        CastCommand::Paint => None,
    }
}

fn host_chars(host: &str) -> bool {
    !host.is_empty()
        && host
            .chars()
            .all(|part| part.is_ascii_alphanumeric() || matches!(part, '.' | '-'))
}

/// A host the address bar accepts, and whether it is a bracketed IPv6 literal.
struct Authority {
    host: String,
    ipv6: bool,
}

/// The host of `authority` (`host`, `host:port` or `[v6]:port`), or `None` when it is empty or holds anything else.
fn authority(authority: &str) -> Option<Authority> {
    let port_ok = |port: &str| !port.is_empty() && port.chars().all(|part| part.is_ascii_digit());

    if let Some(inner) = authority.strip_prefix('[') {
        let (literal, after) = inner.split_once(']')?;
        let ported = after.strip_prefix(':').is_none_or(port_ok);

        return (literal.contains(':')
            && literal
                .chars()
                .all(|part| part.is_ascii_hexdigit() || matches!(part, ':' | '.'))
            && (after.is_empty() || ported))
            .then(|| Authority {
                host: literal.to_ascii_lowercase(),
                ipv6: true,
            });
    }

    let (host, port) = authority
        .split_once(':')
        .map_or((authority, None), |(host, port)| (host, Some(port)));

    (host_chars(host) && port.is_none_or(port_ok)).then(|| Authority {
        host: host.to_ascii_lowercase(),
        ipv6: false,
    })
}

/// What the address bar's text means as a page to load, or `None` if it is not safe or not an address.
///
/// `http://` and `https://` pass as typed and `about:blank` stands. `localhost`, `*.localhost` and an IPv4 address get
/// `http://`; any other host with a dot gets `https://`. `javascript:`, `data:`, `file:` and every other scheme are refused.
#[must_use]
pub fn normalize_url(text: &str) -> Option<String> {
    let text = text.trim();

    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return None;
    }

    let lower = text.to_ascii_lowercase();

    if let Some(rest) = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
    {
        return authority(rest.split(['/', '?', '#']).next()?).map(|_| text.to_owned());
    }

    if lower == "about:blank" {
        return Some(lower);
    }

    let Authority { host, ipv6 } = authority(text.split(['/', '?', '#']).next()?)?;
    let local = ipv6
        || host == "localhost"
        || host.ends_with(".localhost")
        || (host.contains('.')
            && host
                .chars()
                .all(|part| part.is_ascii_digit() || part == '.'));

    if local {
        Some(format!("http://{text}"))
    } else if host.contains('.') {
        Some(format!("https://{text}"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    const VIEW: Viewport = Viewport {
        pane_width: 500,
        pane_height: 300,
        page_width: 1000,
        page_height: 600,
    };
    const NONE: Modifiers = Modifiers::NONE;

    #[test]
    fn a_click_lands_where_the_scaled_frame_shows_it() {
        let request = mouse_request(
            VIEW,
            MouseEvent {
                kind: MouseKind::Pressed,
                left: 250,
                top: 150,
                button: Button::Left,
                held: Button::Left,
                clicks: 1,
                modifiers: Modifiers::CTRL.with(Modifiers::SHIFT),
            },
        );

        assert_eq!(request.method, "Input.dispatchMouseEvent");
        assert_eq!(
            request.params,
            json!({"type": "mousePressed", "x": 500, "y": 300, "button": "left", "buttons": 1, "clickCount": 1, "modifiers": 10, "deltaX": 0, "deltaY": 0})
        );
    }

    #[test]
    fn a_point_past_the_pane_is_clamped_and_a_wheel_carries_its_deltas() {
        let request = mouse_request(
            VIEW,
            MouseEvent {
                kind: MouseKind::Wheel {
                    delta_x: 0,
                    delta_y: -120,
                },
                left: 9_999,
                top: 9_999,
                button: Button::None,
                held: Button::None,
                clicks: 0,
                modifiers: NONE,
            },
        );

        assert_eq!(
            request.params,
            json!({"type": "mouseWheel", "x": 999, "y": 599, "button": "none", "buttons": 0, "clickCount": 0, "modifiers": 0, "deltaX": 0, "deltaY": -120})
        );
    }

    #[test]
    fn a_zero_sized_pane_maps_to_the_origin_instead_of_dividing() {
        let flat = Viewport {
            pane_width: 0,
            ..VIEW
        };
        let request = mouse_request(
            flat,
            MouseEvent {
                kind: MouseKind::Moved,
                left: 10,
                top: 10,
                button: Button::None,
                held: Button::None,
                clicks: 0,
                modifiers: NONE,
            },
        );

        assert_eq!(request.params["x"], json!(0));
    }

    #[rstest]
    #[case::letter(KeyKind::Down, "a", "KeyA", (Some("a"), NONE), json!({"type": "keyDown", "key": "a", "code": "KeyA", "modifiers": 0, "text": "a", "windowsVirtualKeyCode": 65}))]
    #[case::release(KeyKind::Up, "a", "KeyA", (Some("a"), NONE), json!({"type": "keyUp", "key": "a", "code": "KeyA", "modifiers": 0, "windowsVirtualKeyCode": 65}))]
    #[case::ctrl_c_is_a_shortcut_not_text(KeyKind::Down, "c", "KeyC", (Some("c"), Modifiers::CTRL), json!({"type": "rawKeyDown", "key": "c", "code": "KeyC", "modifiers": 2, "windowsVirtualKeyCode": 67, "commands": ["copy"]}))]
    #[case::enter_types_a_return(KeyKind::Down, "Enter", "Enter", (None, NONE), json!({"type": "keyDown", "key": "Enter", "code": "Enter", "modifiers": 0, "text": "\r", "windowsVirtualKeyCode": 13}))]
    #[case::ctrl_a_selects_all(KeyKind::Down, "a", "KeyA", (Some("a"), Modifiers::CTRL), json!({"type": "rawKeyDown", "key": "a", "code": "KeyA", "modifiers": 2, "windowsVirtualKeyCode": 65, "commands": ["selectAll"]}))]
    #[case::ctrl_shift_z_redoes(KeyKind::Down, "Z", "KeyZ", (Some("Z"), Modifiers::CTRL.with(Modifiers::SHIFT)), json!({"type": "rawKeyDown", "key": "Z", "code": "KeyZ", "modifiers": 10, "windowsVirtualKeyCode": 90, "commands": ["redo"]}))]
    #[case::altgr_still_types(KeyKind::Down, "@", "KeyQ", (Some("@"), Modifiers::CTRL.with(Modifiers::ALT)), json!({"type": "keyDown", "key": "@", "code": "KeyQ", "modifiers": 3, "text": "@"}))]
    #[case::arrow(KeyKind::Down, "ArrowLeft", "ArrowLeft", (None, NONE), json!({"type": "rawKeyDown", "key": "ArrowLeft", "code": "ArrowLeft", "modifiers": 0, "windowsVirtualKeyCode": 37}))]
    fn keys_become_key_events(
        #[case] kind: KeyKind,
        #[case] key: &str,
        #[case] code: &str,
        #[case] typed: (Option<&str>, Modifiers),
        #[case] want: Value,
    ) {
        let request = key_request(KeyEvent {
            kind,
            key,
            code,
            text: typed.0,
            modifiers: typed.1,
        });

        assert_eq!(request.method, "Input.dispatchKeyEvent");
        assert_eq!(request.params, want);
    }

    #[test]
    fn paste_inserts_text_and_copy_reads_the_selection() {
        assert_eq!(
            paste_request("héllo\n"),
            Request {
                method: "Input.insertText",
                params: json!({"text": "héllo\n"})
            }
        );
        assert_eq!(copy_request().method, "Runtime.evaluate");
        assert_eq!(copy_request().params["returnByValue"], json!(true));
    }

    #[rstest]
    #[case(CastCommand::Stop, Some(("Page.stopScreencast", json!({}))))]
    #[case(CastCommand::Ack { session_id: 7 }, Some(("Page.screencastFrameAck", json!({"sessionId": 7}))))]
    #[case(CastCommand::Start { every_nth_frame: 6, quality: 70, max_width: 1920, max_height: 1080 }, Some(("Page.startScreencast", json!({"format": "jpeg", "quality": 70, "maxWidth": 1920, "maxHeight": 1080, "everyNthFrame": 6}))))]
    #[case(CastCommand::Paint, None)]
    fn screencast_commands_become_requests(
        #[case] command: CastCommand,
        #[case] want: Option<(&'static str, Value)>,
    ) {
        assert_eq!(
            cast_request(command).map(|request| (request.method, request.params)),
            want
        );
    }

    #[rstest]
    #[case::as_typed("https://example.com/a?b=c", Some("https://example.com/a?b=c"))]
    #[case::http_as_typed("HTTP://x.test", Some("HTTP://x.test"))]
    #[case::blank("about:blank", Some("about:blank"))]
    #[case::localhost_port("localhost:3000/app", Some("http://localhost:3000/app"))]
    #[case::dev_subdomain("app.localhost:8080", Some("http://app.localhost:8080"))]
    #[case::ip("127.0.0.1:5173", Some("http://127.0.0.1:5173"))]
    #[case::ipv6("[::1]:8080/x", Some("http://[::1]:8080/x"))]
    #[case::bare_scheme("https://", None)]
    #[case::scheme_with_junk_host("http://exa mple", None)]
    #[case::domain("example.com/docs", Some("https://example.com/docs"))]
    #[case::trimmed("  example.org  ", Some("https://example.org"))]
    #[case::javascript("javascript:alert(1)", None)]
    #[case::data("data:text/html,hi", None)]
    #[case::file("file:///etc/passwd", None)]
    #[case::ftp("ftp://example.com", None)]
    #[case::single_word("hello", None)]
    #[case::spaces("two words.com", None)]
    #[case::empty("   ", None)]
    #[case::bad_port("localhost:abc", None)]
    fn the_address_bar_loads_only_addresses(#[case] typed: &str, #[case] want: Option<&str>) {
        assert_eq!(normalize_url(typed).as_deref(), want);
    }
}
