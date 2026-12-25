use alacritty_terminal::term::TermMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseTracking {
    /// The host keeps the mouse.
    Off,
    /// Mode 1000: presses, releases and the wheel.
    Click,
    /// Mode 1002: also motion while a button is held.
    Drag,
    /// Mode 1003: also motion with no button.
    Motion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEncoding {
    /// `CSI M` and three bytes; columns and rows past 222 cannot be written.
    Normal,
    /// Mode 1005: `CSI M` with UTF-8 coordinates; reaches 2015.
    Utf8,
    /// Mode 1006: `CSI <` with decimal fields; no limit, and a release names its button.
    Sgr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wheel {
    /// A mouse report like any other event.
    Report,
    /// Arrow keys: the program is on the alternate screen and asked for alternate scroll.
    Arrows,
    /// The host's scrollback.
    Viewport,
}

/// Kitty progressive enhancement flags the program pushed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KittyFlags(u8);

impl KittyFlags {
    /// Ambiguous escape codes are written as `CSI u`.
    pub const DISAMBIGUATE: u8 = 1;
    /// Repeat and release events are reported.
    pub const EVENT_TYPES: u8 = 2;
    /// Text keys too are reported as escape codes.
    pub const ALL_KEYS: u8 = 8;
    /// The text a key produced is reported with it.
    pub const ASSOCIATED_TEXT: u8 = 16;

    /// The legacy encoding.
    pub const NONE: Self = Self(0);

    /// For tests and hosts that track the protocol themselves.
    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        Self(bits)
    }

    #[must_use]
    pub const fn contains(self, flag: u8) -> bool {
        self.0 & flag == flag
    }

    #[must_use]
    pub const fn any(self) -> bool {
        self.0 != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputModes {
    /// DECCKM: arrow, home and end keys use `SS3`.
    pub application_cursor: bool,
    /// Mode 2004: a paste is wrapped in `CSI 200 ~` and `CSI 201 ~`.
    pub bracketed_paste: bool,
    /// Mode 1004.
    pub focus_reporting: bool,
    pub mouse: MouseTracking,
    pub mouse_encoding: MouseEncoding,
    pub wheel: Wheel,
    pub kitty: KittyFlags,
}

impl InputModes {
    pub const DEFAULT: Self = Self {
        application_cursor: false,
        bracketed_paste: false,
        focus_reporting: false,
        mouse: MouseTracking::Off,
        mouse_encoding: MouseEncoding::Normal,
        wheel: Wheel::Viewport,
        kitty: KittyFlags::NONE,
    };

    pub(crate) fn from_term(mode: TermMode) -> Self {
        let mouse = if mode.contains(TermMode::MOUSE_MOTION) {
            MouseTracking::Motion
        } else if mode.contains(TermMode::MOUSE_DRAG) {
            MouseTracking::Drag
        } else if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
            MouseTracking::Click
        } else {
            MouseTracking::Off
        };
        let wheel = if mouse != MouseTracking::Off {
            Wheel::Report
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            Wheel::Arrows
        } else {
            Wheel::Viewport
        };
        let mouse_encoding = if mode.contains(TermMode::SGR_MOUSE) {
            MouseEncoding::Sgr
        } else if mode.contains(TermMode::UTF8_MOUSE) {
            MouseEncoding::Utf8
        } else {
            MouseEncoding::Normal
        };
        Self {
            application_cursor: mode.contains(TermMode::APP_CURSOR),
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
            focus_reporting: mode.contains(TermMode::FOCUS_IN_OUT),
            mouse,
            mouse_encoding,
            wheel,
            kitty: kitty_of(mode),
        }
    }
}

fn kitty_of(mode: TermMode) -> KittyFlags {
    let table = [
        (TermMode::DISAMBIGUATE_ESC_CODES, KittyFlags::DISAMBIGUATE),
        (TermMode::REPORT_EVENT_TYPES, KittyFlags::EVENT_TYPES),
        (TermMode::REPORT_ALL_KEYS_AS_ESC, KittyFlags::ALL_KEYS),
        (
            TermMode::REPORT_ASSOCIATED_TEXT,
            KittyFlags::ASSOCIATED_TEXT,
        ),
    ];
    KittyFlags(
        table
            .iter()
            .filter(|(term, _)| mode.contains(*term))
            .fold(0, |bits, (_, flag)| bits | flag),
    )
}
