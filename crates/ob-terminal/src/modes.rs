//! The terminal modes that decide how input is encoded, read off the emulator.

use alacritty_terminal::term::TermMode;

/// Which mouse events the program asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseTracking {
    /// No mouse reporting: the host keeps the mouse.
    Off,
    /// Presses, releases and the wheel (mode 1000).
    Click,
    /// Also motion while a button is held (mode 1002).
    Drag,
    /// Also motion with no button (mode 1003).
    Motion,
}

/// How a mouse event is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEncoding {
    /// `CSI M` and three bytes; columns and rows past 222 cannot be written.
    Normal,
    /// `CSI M` with UTF-8 coordinates (mode 1005); reaches 2015.
    Utf8,
    /// `CSI <` with decimal fields (mode 1006); no limit, and a release names its button.
    Sgr,
}

/// What the mouse wheel does for the current mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wheel {
    /// It is a mouse report like any other event.
    Report,
    /// It becomes arrow keys: the program is on the alternate screen and asked for alternate scroll.
    Arrows,
    /// It scrolls the host's scrollback.
    Viewport,
}

/// The progressive enhancement flags of the kitty keyboard protocol that the program pushed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KittyFlags(u8);

impl KittyFlags {
    /// Escape codes that would be ambiguous are written as `CSI u`.
    pub const DISAMBIGUATE: u8 = 1;
    /// Repeat and release events are reported.
    pub const EVENT_TYPES: u8 = 2;
    /// Every key is reported as an escape code, text keys too.
    pub const ALL_KEYS: u8 = 8;
    /// The text a key produced is reported with it.
    pub const ASSOCIATED_TEXT: u8 = 16;

    /// No flag set: the legacy encoding.
    pub const NONE: Self = Self(0);

    /// Builds flags from raw bits, for tests and hosts that track the protocol themselves.
    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        Self(bits)
    }

    /// Whether every bit of `flag` is set.
    #[must_use]
    pub const fn contains(self, flag: u8) -> bool {
        self.0 & flag == flag
    }

    /// Whether any flag is set.
    #[must_use]
    pub const fn any(self) -> bool {
        self.0 != 0
    }
}

/// The modes input encoding reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputModes {
    /// Arrow, home and end keys use `SS3` (DECCKM).
    pub application_cursor: bool,
    /// A paste is wrapped in `CSI 200 ~` and `CSI 201 ~` (mode 2004).
    pub bracketed_paste: bool,
    /// Focus changes are reported (mode 1004).
    pub focus_reporting: bool,
    /// Which mouse events are reported.
    pub mouse: MouseTracking,
    /// How they are written.
    pub mouse_encoding: MouseEncoding,
    /// What the wheel does.
    pub wheel: Wheel,
    /// The kitty keyboard flags in force.
    pub kitty: KittyFlags,
}

impl InputModes {
    /// The modes of a fresh terminal: legacy keys, no mouse, no bracketed paste.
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
