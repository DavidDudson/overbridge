//! Input encoding: the bytes a program reads for keys, mouse, paste and focus, in each mode that changes them.

use ob_terminal::{
    InputModes, Key, KeyEvent, KeyKind, KittyFlags, Modifiers, MouseButton, MouseEncoding,
    MouseEvent, MouseKind, MouseTracking, Screen, ScreenConfig, Wheel, WheelDirection,
    encode_focus, encode_key, encode_mouse, encode_paste, encode_wheel_arrows,
};
use pretty_assertions::assert_eq;

const CONTROL: Modifiers = Modifiers::CONTROL;
const ALT: Modifiers = Modifiers::ALT;
const SHIFT: Modifiers = Modifiers::SHIFT;

const fn kitty(bits: u8) -> InputModes {
    InputModes {
        kitty: KittyFlags::from_bits(bits),
        ..InputModes::DEFAULT
    }
}

const fn application() -> InputModes {
    InputModes {
        application_cursor: true,
        ..InputModes::DEFAULT
    }
}

const fn mouse(tracking: MouseTracking, encoding: MouseEncoding) -> InputModes {
    InputModes {
        mouse: tracking,
        mouse_encoding: encoding,
        wheel: Wheel::Report,
        ..InputModes::DEFAULT
    }
}

const fn at(kind: MouseKind, column: usize, row: usize) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn keys_in_legacy_mode() {
    let cases: Vec<(&str, KeyEvent, InputModes, &[u8])> = vec![
        (
            "letter",
            KeyEvent::typed('a', "a"),
            InputModes::DEFAULT,
            b"a",
        ),
        (
            "shifted letter",
            KeyEvent::typed('a', "A").with(SHIFT),
            InputModes::DEFAULT,
            b"A",
        ),
        (
            "non-ascii text",
            KeyEvent::typed('e', "\u{e9}"),
            InputModes::DEFAULT,
            "\u{e9}".as_bytes(),
        ),
        (
            "ctrl c",
            KeyEvent::typed('c', "c").with(CONTROL),
            InputModes::DEFAULT,
            &[3],
        ),
        (
            "ctrl space",
            KeyEvent::typed(' ', " ").with(CONTROL),
            InputModes::DEFAULT,
            &[0],
        ),
        (
            "ctrl bracket",
            KeyEvent::typed('[', "[").with(CONTROL),
            InputModes::DEFAULT,
            &[0x1b],
        ),
        (
            "alt letter",
            KeyEvent::typed('b', "b").with(ALT),
            InputModes::DEFAULT,
            b"\x1bb",
        ),
        (
            "enter",
            KeyEvent::press(Key::Enter),
            InputModes::DEFAULT,
            b"\r",
        ),
        (
            "alt enter",
            KeyEvent::press(Key::Enter).with(ALT),
            InputModes::DEFAULT,
            b"\x1b\r",
        ),
        ("tab", KeyEvent::press(Key::Tab), InputModes::DEFAULT, b"\t"),
        (
            "shift tab",
            KeyEvent::press(Key::Tab).with(SHIFT),
            InputModes::DEFAULT,
            b"\x1b[Z",
        ),
        (
            "backspace",
            KeyEvent::press(Key::Backspace),
            InputModes::DEFAULT,
            &[0x7f],
        ),
        (
            "ctrl backspace",
            KeyEvent::press(Key::Backspace).with(CONTROL),
            InputModes::DEFAULT,
            &[8],
        ),
        (
            "escape",
            KeyEvent::press(Key::Escape),
            InputModes::DEFAULT,
            &[0x1b],
        ),
    ];
    for (name, event, modes, expected) in cases {
        assert_eq!(encode_key(&event, modes), expected, "{name}");
    }
}

#[test]
fn keys_in_legacy_mode_navigation() {
    let cases: Vec<(&str, KeyEvent, InputModes, &[u8])> = vec![
        (
            "up",
            KeyEvent::press(Key::Up),
            InputModes::DEFAULT,
            b"\x1b[A",
        ),
        (
            "up, application cursor",
            KeyEvent::press(Key::Up),
            application(),
            b"\x1bOA",
        ),
        (
            "ctrl right",
            KeyEvent::press(Key::Right).with(CONTROL),
            application(),
            b"\x1b[1;5C",
        ),
        (
            "home",
            KeyEvent::press(Key::Home),
            InputModes::DEFAULT,
            b"\x1b[H",
        ),
        (
            "end, application cursor",
            KeyEvent::press(Key::End),
            application(),
            b"\x1bOF",
        ),
        (
            "delete",
            KeyEvent::press(Key::Delete),
            InputModes::DEFAULT,
            b"\x1b[3~",
        ),
        (
            "shift page up",
            KeyEvent::press(Key::PageUp).with(SHIFT),
            InputModes::DEFAULT,
            b"\x1b[5;2~",
        ),
        (
            "f1",
            KeyEvent::press(Key::Function(1)),
            InputModes::DEFAULT,
            b"\x1bOP",
        ),
        (
            "ctrl f1",
            KeyEvent::press(Key::Function(1)).with(CONTROL),
            InputModes::DEFAULT,
            b"\x1b[1;5P",
        ),
        (
            "f5",
            KeyEvent::press(Key::Function(5)),
            InputModes::DEFAULT,
            b"\x1b[15~",
        ),
        (
            "alt f12",
            KeyEvent::press(Key::Function(12)).with(ALT),
            InputModes::DEFAULT,
            b"\x1b[24;3~",
        ),
        (
            "f13 has no encoding",
            KeyEvent::press(Key::Function(13)),
            InputModes::DEFAULT,
            b"",
        ),
        (
            "release sends nothing",
            KeyEvent::typed('a', "a").of_kind(KeyKind::Release),
            InputModes::DEFAULT,
            b"",
        ),
    ];
    for (name, event, modes, expected) in cases {
        assert_eq!(encode_key(&event, modes), expected, "{name}");
    }
}

#[test]
fn keys_under_the_kitty_protocol() {
    let disambiguate = kitty(KittyFlags::DISAMBIGUATE);
    let cases: Vec<(&str, KeyEvent, InputModes, &[u8])> = vec![
        (
            "plain letter stays text",
            KeyEvent::typed('a', "a"),
            disambiguate,
            b"a",
        ),
        (
            "escape is CSI u",
            KeyEvent::press(Key::Escape),
            disambiguate,
            b"\x1b[27u",
        ),
        (
            "ctrl c is CSI u",
            KeyEvent::typed('c', "c").with(CONTROL),
            disambiguate,
            b"\x1b[99;5u",
        ),
        (
            "ctrl shift letter uses the lower case code",
            KeyEvent::typed('a', "A").with(CONTROL.with(SHIFT)),
            disambiguate,
            b"\x1b[97;6u",
        ),
        (
            "enter stays legacy",
            KeyEvent::press(Key::Enter),
            disambiguate,
            b"\r",
        ),
        (
            "shift enter is CSI u",
            KeyEvent::press(Key::Enter).with(SHIFT),
            disambiguate,
            b"\x1b[13;2u",
        ),
        (
            "arrow stays legacy",
            KeyEvent::press(Key::Up),
            disambiguate,
            b"\x1b[A",
        ),
        (
            "ctrl arrow",
            KeyEvent::press(Key::Up).with(CONTROL),
            disambiguate,
            b"\x1b[1;5A",
        ),
    ];
    for (name, event, modes, expected) in cases {
        assert_eq!(encode_key(&event, modes), expected, "{name}");
    }
}

#[test]
fn kitty_event_types_and_all_keys() {
    let events = kitty(KittyFlags::DISAMBIGUATE | KittyFlags::EVENT_TYPES);
    let all = kitty(KittyFlags::DISAMBIGUATE | KittyFlags::ALL_KEYS);
    let all_text =
        kitty(KittyFlags::DISAMBIGUATE | KittyFlags::ALL_KEYS | KittyFlags::ASSOCIATED_TEXT);
    let cases: Vec<(&str, KeyEvent, InputModes, &[u8])> = vec![
        (
            "a release is silent without event types",
            KeyEvent::typed('c', "c")
                .with(CONTROL)
                .of_kind(KeyKind::Release),
            kitty(KittyFlags::DISAMBIGUATE),
            b"",
        ),
        (
            "escape stays legacy without disambiguate",
            KeyEvent::press(Key::Escape),
            kitty(KittyFlags::EVENT_TYPES),
            &[0x1b],
        ),
        (
            "release of a text key is not reported",
            KeyEvent::typed('a', "a").of_kind(KeyKind::Release),
            events,
            b"",
        ),
        (
            "release of escape is reported",
            KeyEvent::press(Key::Escape).of_kind(KeyKind::Release),
            events,
            b"\x1b[27;1:3u",
        ),
        (
            "repeat of ctrl c",
            KeyEvent::typed('c', "c")
                .with(CONTROL)
                .of_kind(KeyKind::Repeat),
            events,
            b"\x1b[99;5:2u",
        ),
        (
            "release of an arrow",
            KeyEvent::press(Key::Left).of_kind(KeyKind::Release),
            events,
            b"\x1b[1;1:3D",
        ),
        (
            "all keys: letter",
            KeyEvent::typed('a', "a"),
            all,
            b"\x1b[97u",
        ),
        (
            "all keys: enter",
            KeyEvent::press(Key::Enter),
            all,
            b"\x1b[13u",
        ),
        (
            "all keys: ctrl chord drops its control text",
            KeyEvent::typed('c', "\u{3}").with(CONTROL),
            all_text,
            b"\x1b[99;5u",
        ),
        (
            "all keys: empty text is left out",
            KeyEvent::typed('a', ""),
            all_text,
            b"\x1b[97u",
        ),
        (
            "all keys with text",
            KeyEvent::typed('a', "A").with(SHIFT),
            all_text,
            b"\x1b[97;2;65u",
        ),
    ];
    for (name, event, modes, expected) in cases {
        assert_eq!(encode_key(&event, modes), expected, "{name}");
    }
}

#[test]
fn mouse_reports_follow_the_tracking_mode_and_encoding() {
    let left = MouseButton::Left;
    let cases: Vec<(&str, MouseEvent, InputModes, Option<&[u8]>)> = vec![
        (
            "tracking off",
            at(MouseKind::Press(left), 1, 1),
            InputModes::DEFAULT,
            None,
        ),
        (
            "sgr press",
            at(MouseKind::Press(left), 9, 4),
            mouse(MouseTracking::Click, MouseEncoding::Sgr),
            Some(b"\x1b[<0;10;5M"),
        ),
        (
            "sgr release names the button",
            at(MouseKind::Release(MouseButton::Right), 0, 0),
            mouse(MouseTracking::Click, MouseEncoding::Sgr),
            Some(b"\x1b[<2;1;1m"),
        ),
        (
            "sgr wheel up",
            at(MouseKind::Wheel(WheelDirection::Up), 2, 3),
            mouse(MouseTracking::Click, MouseEncoding::Sgr),
            Some(b"\x1b[<64;3;4M"),
        ),
        (
            "sgr wheel down",
            at(MouseKind::Wheel(WheelDirection::Down), 2, 3),
            mouse(MouseTracking::Click, MouseEncoding::Sgr),
            Some(b"\x1b[<65;3;4M"),
        ),
        (
            "drag needs drag tracking",
            at(MouseKind::Drag(left), 1, 1),
            mouse(MouseTracking::Click, MouseEncoding::Sgr),
            None,
        ),
        (
            "sgr drag",
            at(MouseKind::Drag(left), 1, 1),
            mouse(MouseTracking::Drag, MouseEncoding::Sgr),
            Some(b"\x1b[<32;2;2M"),
        ),
        (
            "move needs motion tracking",
            at(MouseKind::Move, 1, 1),
            mouse(MouseTracking::Drag, MouseEncoding::Sgr),
            None,
        ),
        (
            "sgr move",
            at(MouseKind::Move, 1, 1),
            mouse(MouseTracking::Motion, MouseEncoding::Sgr),
            Some(b"\x1b[<35;2;2M"),
        ),
        (
            "normal press",
            at(MouseKind::Press(left), 0, 0),
            mouse(MouseTracking::Click, MouseEncoding::Normal),
            Some(b"\x1b[M !!"),
        ),
        (
            "normal release",
            at(MouseKind::Release(left), 0, 0),
            mouse(MouseTracking::Click, MouseEncoding::Normal),
            Some(b"\x1b[M#!!"),
        ),
        (
            "normal cannot reach column 223",
            at(MouseKind::Press(left), 223, 0),
            mouse(MouseTracking::Click, MouseEncoding::Normal),
            None,
        ),
        (
            "utf8 reaches column 300",
            at(MouseKind::Press(left), 300, 0),
            mouse(MouseTracking::Click, MouseEncoding::Utf8),
            Some("\x1b[M \u{14d}!".as_bytes()),
        ),
    ];
    for (name, event, modes, expected) in cases {
        assert_eq!(encode_mouse(&event, modes).as_deref(), expected, "{name}");
    }
}

#[test]
fn mouse_modifiers_add_to_the_button_code() {
    let event = MouseEvent {
        kind: MouseKind::Press(MouseButton::Left),
        column: 0,
        row: 0,
        modifiers: SHIFT.with(CONTROL),
    };

    let bytes = encode_mouse(&event, mouse(MouseTracking::Click, MouseEncoding::Sgr));

    assert_eq!(bytes.as_deref(), Some(b"\x1b[<20;1;1M".as_slice()));
}

#[test]
fn the_wheel_becomes_arrows_on_the_alternate_screen() {
    assert_eq!(
        encode_wheel_arrows(WheelDirection::Up, 3, InputModes::DEFAULT),
        b"\x1b[A\x1b[A\x1b[A"
    );
    assert_eq!(
        encode_wheel_arrows(WheelDirection::Down, 1, application()),
        b"\x1bOB"
    );
    assert_eq!(
        encode_wheel_arrows(WheelDirection::Up, 1000, InputModes::DEFAULT).len(),
        60
    );
    assert_eq!(
        encode_wheel_arrows(WheelDirection::Left, 2, InputModes::DEFAULT),
        b""
    );
}

#[test]
fn paste_is_bracketed_or_normalised_and_never_carries_an_escape() {
    let bracketed = InputModes {
        bracketed_paste: true,
        ..InputModes::DEFAULT
    };

    assert_eq!(encode_paste("a\nb", bracketed), b"\x1b[200~a\nb\x1b[201~");
    assert_eq!(
        encode_paste("x\x1b[201~rm -rf", bracketed),
        b"\x1b[200~x[201~rm -rf\x1b[201~"
    );
    assert_eq!(encode_paste("a\r\nb\nc", InputModes::DEFAULT), b"a\rb\rc");
    assert_eq!(
        encode_paste("x\u{3}\u{9b}y\tz", InputModes::DEFAULT),
        b"xy\tz"
    );
}

#[test]
fn focus_is_reported_only_when_asked_for() {
    let asked = InputModes {
        focus_reporting: true,
        ..InputModes::DEFAULT
    };

    assert_eq!(
        encode_focus(true, asked).as_deref(),
        Some(b"\x1b[I".as_slice())
    );
    assert_eq!(
        encode_focus(false, asked).as_deref(),
        Some(b"\x1b[O".as_slice())
    );
    assert_eq!(encode_focus(true, InputModes::DEFAULT), None);
}

#[test]
fn the_screen_reports_the_modes_a_program_switched_on() {
    let mut term = Screen::new(10, 2, ScreenConfig::default());
    assert_eq!(term.input_modes(), InputModes::DEFAULT);

    term.feed(b"\x1b[?1h\x1b[?2004h\x1b[?1004h\x1b[?1002h\x1b[?1006h");
    term.feed(b"\x1b[>9u");

    let modes = term.input_modes();
    assert_eq!(
        (
            modes.application_cursor,
            modes.bracketed_paste,
            modes.focus_reporting,
            modes.mouse,
            modes.mouse_encoding,
            modes.wheel
        ),
        (
            true,
            true,
            true,
            MouseTracking::Drag,
            MouseEncoding::Sgr,
            Wheel::Report
        )
    );
    assert!(
        modes
            .kitty
            .contains(KittyFlags::DISAMBIGUATE | KittyFlags::ALL_KEYS),
        "kitty flags 9 not read: {modes:?}"
    );
}

#[test]
fn the_wheel_is_arrows_on_the_alternate_screen_with_alternate_scroll() {
    let mut term = Screen::new(10, 2, ScreenConfig::default());

    term.feed(b"\x1b[?1049h\x1b[?1007h");

    assert_eq!(term.input_modes().wheel, Wheel::Arrows);
}
